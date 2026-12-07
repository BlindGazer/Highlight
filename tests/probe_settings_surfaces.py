"""Observe only candidate-owned windows on a non-input desktop; never send system input."""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import re
import tempfile
import time
import uuid
from pathlib import Path

import check_windows_lifecycle as t
from probe_acceptance_windows import Startup, Process, frame, tray_fixture
from probe_uninstall_ui import require


def run(exe, sha, out, zero_host=False, names_only=False, skip_tray=False):
    exe=exe.resolve(strict=True);root=exe.parent.parent
    require(root.parent==Path(tempfile.gettempdir()).resolve() and re.fullmatch('Highlight-Setup-Test-[0-9a-f]{32}',root.name) and exe.name=='highlight.exe','use dedicated fixture')
    require(not C.windll.shell32.IsUserAnAdmin(),'ordinary token only')
    require(hashlib.sha256(exe.read_bytes()).hexdigest()==sha.lower(),'wrong image')
    out.mkdir(parents=True,exist_ok=False); report={'sha256':sha,'surfaces':{},'input':'addressed messages only; not physical input, shell or taskbar evidence'}
    a,u,k,h,i,d=t.api,t.U,t.K,t.H,t.I,t.D;name='HighlightSurfaces'+uuid.uuid4().hex
    desk=a(u,'CreateDesktopW',h,W.LPCWSTR,h,h,d,d,h)(name,None,None,0,511,None);require(desk,'desktop')
    tid=a(k,'GetCurrentThreadId',d)();original=a(u,'GetThreadDesktop',h,d)(tid);bind=a(u,'SetThreadDesktop',i,h);p=Process();fixture=None
    def own(w):
        pid=d();require(w and t.waitproc(p.handle,0)==258 and t.pidof(w,C.byref(pid))==p.tid and pid.value==p.pid,'unexpected surface')
    def rows():
        found=[]
        @t.CB
        def each(w,_):
            pid=d()
            if t.pidof(w,C.byref(pid))==p.tid and pid.value==p.pid:
                c=C.create_unicode_buffer(100);s=C.create_unicode_buffer(100);t.cls(w,c,100);t.title(w,s,100);found.append((w,c.value,s.value))
            return 1
        a(u,'EnumDesktopWindows',i,h,t.CB,W.LPARAM)(desk,each,0);return found
    def wait(fn):
        end=time.monotonic()+3
        while time.monotonic()<end:
            v=fn()
            if v:return v
            time.sleep(.05)
        raise RuntimeError('surface/state unavailable')
    def post(w,m,x=0,y=0):own(w);require(t.post(w,m,x,y),'post')
    class GuiInfo(C.Structure):
        _fields_=[('size',d),('flags',d),('active',h),('focus',h),('capture',h),('menu_owner',h),('move',h),('caret',h),('rect',W.RECT)]
    def target_focus():
        gui=GuiInfo();gui.size=C.sizeof(gui);require(a(u,'GetGUIThreadInfo',i,d,C.POINTER(GuiInfo))(p.tid,C.byref(gui)),'thread state');result={}
        for key in ('active','focus','menu_owner'):
            w=getattr(gui,key);pid=d();result[key]=w if w and t.pidof(w,C.byref(pid))==p.tid and pid.value==p.pid else None
        return result
    def observed_callback(event,label):
        role={host:'host',panel:'panel',t.owner(panel,4):'input'}
        for w,c,title in rows():
            if title=='Настройки' or (t.child(w,20) and t.child(w,21)):role[w]='prefs'
        def classify(w):
            if not w:return 'NULL'
            return role.get(w,'unclassified')
        gui=GuiInfo();gui.size=C.sizeof(gui);ok=a(u,'GetGUIThreadInfo',i,d,C.POINTER(GuiInfo))(p.tid,C.byref(gui))
        report.setdefault('callback_samples',[]).append(dict(event=label,active=classify(gui.active) if ok else 'query failed',foreground=classify(a(u,'GetForegroundWindow',h)())))
        post(host,0x8002,0,(1<<16)|event)
    def screenshot(label,w,action):
        own(w);row=report['surfaces'].setdefault(label,{});row.update(hwnd=w,pid=p.pid,action=action)
        def rect(hwnd):
            own(hwnd);r=W.RECT();require(a(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(hwnd,C.byref(r)),'window bounds');return [r.left,r.top,r.right,r.bottom]
        row['screen_rect_px']=rect(w);origin=W.POINT();require(a(u,'ClientToScreen',i,h,C.POINTER(W.POINT))(w,C.byref(origin)),'client origin');row['client_origin_px']=[origin.x,origin.y];row['dpi']=a(u,'GetDpiForWindow',d,h)(w)
        if label in ('settings-selected','settings-disabled'):
            row['children']=[]
            @t.CB
            def measure(child,_):
                pid=d()
                if t.pidof(child,C.byref(pid))==p.tid and pid.value==p.pid and t.visible(child):
                    r=rect(child);cn=C.create_unicode_buffer(60);t.cls(child,cn,60);row['children'].append(dict(hwnd=child,control_id=a(u,'GetDlgCtrlID',i,h)(child),cls=cn.value,client_rect_px=[r[0]-origin.x,r[1]-origin.y,r[2]-origin.x,r[3]-origin.y]))
                return 1
            a(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(w,measure,0)
        gui=GuiInfo();gui.size=C.sizeof(gui)
        if a(u,'GetGUIThreadInfo',i,d,C.POINTER(GuiInfo))(p.tid,C.byref(gui)):
            row['candidate_thread_focus']={}
            for tag in ('active','focus','menu_owner'):
                window=getattr(gui,tag);pid=d();row['candidate_thread_focus'][tag]=window if window and t.pidof(window,C.byref(pid))==p.tid and pid.value==p.pid else None
        for method in ('PrintWindow','WM_PRINT'):
            try:
                img=frame(w,own,method);hist=img.convert('L').histogram();require(sum(bool(x) for x in hist)>5 and sum(hist)-max(hist)>80,'uniform or sentinel image')
                path=out/(label+'.png');img.save(path);row.update(image=path.name,image_sha256=hashlib.sha256(path.read_bytes()).hexdigest(),method=method,size=list(img.size),status='pixels pending visual inspection');return
            except (RuntimeError,OSError) as e:row.setdefault('capture_errors',[]).append(str(e))
    def msaa_menu(w):
        # OBJID_CLIENT on this one verified popup, never the desktop accessibility root.
        own(w);cn=C.create_unicode_buffer(32);t.cls(w,cn,32);require(cn.value=='#32768','expected real popup')
        ole=C.OleDLL('ole32');oleacc=C.WinDLL('oleacc');aut=C.WinDLL('oleaut32');iid=(C.c_byte*16).from_buffer_copy(uuid.UUID('618736e0-3c3d-11cf-810c-00aa00389b71').bytes_le)
        class Variant(C.Structure):_fields_=[('type',C.c_ushort),('reserved',C.c_ushort*3),('value',C.c_long),('padding',C.c_byte*12)]
        def call(obj,index,ret,*args):
            ptr=C.cast(obj,C.POINTER(C.POINTER(C.c_void_p))).contents[index];return C.WINFUNCTYPE(ret,C.c_void_p,*args)(ptr)
        ole.CoInitialize(None);obj=C.c_void_p();records=[]
        try:
            fn=oleacc.AccessibleObjectFromWindow;fn.argtypes=[h,d,C.c_void_p,C.POINTER(C.c_void_p)];fn.restype=C.c_long;own(w);hr=fn(w,0xfffffffc,C.byref(iid),C.byref(obj));require(hr==0 and obj.value,'MSAA object unavailable '+hex(hr&0xffffffff));count=C.c_long();require(call(obj,8,C.c_long,C.POINTER(C.c_long))(obj,C.byref(count))==0 and 0<=count.value<=32,'MSAA count')
            for idx in range(1,count.value+1):
                own(w);v=Variant();v.type=3;v.value=idx;bstr=C.c_void_p();hr=call(obj,10,C.c_long,Variant,C.POINTER(C.c_void_p))(obj,v,C.byref(bstr));text=None
                if bstr.value:
                    try:text=C.wstring_at(bstr)
                    finally:a(aut,'SysFreeString',None,C.c_void_p)(bstr)
                records.append(dict(child_id=idx,hresult=hr,name=text))
            return records
        finally:
            if obj.value:call(obj,2,C.c_ulong)(obj)
            ole.CoUninitialize()
    def menu():return next((w for w,c,_ in rows() if c=='#32768' and t.visible(w)),None)
    try:
        require(bind(desk),'bind');a(u,'SetThreadDpiAwarenessContext',h,h)(h(-4));fixture=tray_fixture(desk)
        si=Startup();si.cb=C.sizeof(si);si.desktop=name
        require(a(k,'CreateProcessW',i,W.LPCWSTR,h,h,h,i,d,h,W.LPCWSTR,C.POINTER(Startup),C.POINTER(Process))(str(exe),None,None,None,False,0,None,str(exe.parent),C.byref(si),C.byref(p)),'launch');require(t.matches_image(p.handle,exe),'image');report['pid']=p.pid
        panel=wait(lambda:next((w for w,c,_ in rows() if c=='HighlightExperiment' and t.child(w,15)),None))
        def host_window():
            for w,c,title in rows():
                if c=='HighlightExperiment' and title=='Highlight' and not t.owner(w,4):
                    rect=W.RECT();own(w)
                    if a(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(w,C.byref(rect)) and rect.left==rect.right and rect.top==rect.bottom:return w
        host=wait(host_window)
        report['startup_windows']=[{'hwnd':w,'class':c,'title':title,'owner':t.owner(w,4),'visible':bool(t.visible(w))} for w,c,title in rows()];report['panel_host']=[panel,host]
        # The ordinary desktop may already own Ctrl+Win+Z. Dismiss only the verified
        # candidate's startup warning so its normal message loop can begin.
        time.sleep(.35)
        for dialog,cls,title in rows():
            if cls=='#32770' and title=='Highlight' and t.owner(dialog,4)==host and t.visible(dialog):
                texts=[]
                @t.CB
                def inspect_control(child,_):
                    own(child);buf=C.create_unicode_buffer(1024);t.title(child,buf,1024);texts.append(buf.value);return 1
                a(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(dialog,inspect_control,0)
                if any('Ctrl+Win+Z' in text for text in texts):
                    post(t.child(dialog,1),0xf5);wait(lambda:not t.visible(dialog));report['dismissed_own_hotkey_warning']=True
        if names_only:
            for label,control in [('color',15),('shape',22)]:
                diagnostic=False
                if not t.visible(panel):
                    post(host,0x312,1,(90<<16)|10)
                    try:wait(lambda:t.visible(panel))
                    except RuntimeError:
                        own(panel);a(u,'ShowWindowAsync',i,h,i)(panel,4);wait(lambda:t.visible(panel));diagnostic=True
                report.setdefault('panel_diagnostic_show',{})[label]=diagnostic
                post(t.child(panel,control),0xf5);w=wait(menu);own(w);report['surfaces'][label]={'hwnd':w,'provider':'MSAA OBJID_CLIENT','msaa_items':msaa_menu(w)};screenshot(label,w,'posted BM_CLICK to owned panel button '+str(control))
                if label=='color':
                    hm=t.msg(w,0x1e1);idx=next((idx for idx in range(a(u,'GetMenuItemCount',i,h)(hm)) if a(u,'GetSubMenu',h,h,i)(hm,idx)),None)
                    if idx is not None:
                        r=W.RECT();require(a(u,'GetMenuItemRect',i,h,h,i,C.POINTER(W.RECT))(None,hm,idx,C.byref(r)),'submenu anchor');pt=W.POINT((r.left+r.right)//2,(r.top+r.bottom)//2);a(u,'ScreenToClient',i,h,C.POINTER(W.POINT))(w,C.byref(pt));xy=(pt.y<<16)|(pt.x&65535);post(w,0x200,0,xy);post(w,0x201,1,xy);post(w,0x202,0,xy);sub=wait(lambda:next((n for n,c,_ in rows() if c=='#32768' and n!=w and t.visible(n)),None));screenshot('color-more',sub,'posted click on owned native submenu');report['surfaces']['color-more']['msaa_items']=msaa_menu(sub);post(sub,0x100,27);wait(lambda:not t.visible(sub))
                if t.visible(w):post(w,0x100,27)
                wait(lambda:not menu() and not target_focus()['menu_owner'])
            return
        icon=t.Icon(C.sizeof(t.Icon),host,1);trayrect=W.RECT();cursor=W.POINT();C.set_last_error(0)
        got_cursor=bool(a(u,'GetCursorPos',i,C.POINTER(W.POINT))(C.byref(cursor)));cursor_error=C.get_last_error()
        report['tray_preconditions']={'icon_rect_hresult':t.rect(C.byref(icon),C.byref(trayrect)),'get_cursor_pos':got_cursor,'cursor_error':cursor_error,'host_is_foreground':a(u,'GetForegroundWindow',h)()==host}
        try:
            if skip_tray:raise RuntimeError('tray callback explicitly skipped')
            observed_callback(0x7b,'initial WM_CONTEXTMENU');w=wait(menu);screenshot('tray',w,'posted tray callback WM_CONTEXTMENU; notification sink is a fixture');own(w);hm=t.msg(w,0x1e1);post(w,0x100,0x28);wait(lambda:a(u,'GetMenuState',d,h,i,i)(hm,0,0x400)&0x80);post(w,0x100,13)
        except (RuntimeError,OSError) as e:
            report['surfaces'].setdefault('tray',{})['action_error']=str(e)
            if menu():post(menu(),0x100,27)
        prefs=wait(lambda:next((w for w,c,title in rows() if title=='Настройки' or (t.child(w,20) and t.child(w,21))),None));own(prefs)
        natural=bool(t.visible(prefs));action='posted tray submenu activation'
        if not natural:a(u,'ShowWindowAsync',i,h,i)(prefs,4);action='ShowWindowAsync diagnostic only; tray route not verified'
        wait(lambda:t.visible(prefs));screenshot('settings',prefs,action)
        config=exe.parent/'settings'/'draft-folder.bin';draft=root/'Neutral drafts';expected=str(draft).encode('utf-16le')
        if draft.is_dir() and config.is_file() and config.read_bytes()==expected:
            button=t.child(prefs,21);own(button);own(prefs)
            # Synchronous WM_COMMAND returns only once the notification handler returns.
            t.msg(prefs,0x111,(5<<16)|21,button);report['double_click_notification_ignored']=not any(c=='#32770' and t.owner(w,4)==prefs and t.visible(w) for w,c,_ in rows()) and config.read_bytes()==expected;require(report['double_click_notification_ignored'],'double-click opened a dialog or changed settings')
            pick=report['picker_cancel']={'before':target_focus()};post(button,0xf5)
            dlg=wait(lambda:next((w for w,c,title in rows() if c=='#32770' and title=='Папка черновиков' and t.owner(w,4)==prefs and t.visible(w)),None));own(dlg)
            cancel=t.child(dlg,2);own(cancel);pick.update(hwnd=dlg,cancel=cancel,during=target_focus());post(cancel,0xf5);wait(lambda:not t.visible(dlg));pick.update(after=target_focus(),config_unchanged=config.read_bytes()==expected)
            require(pick['config_unchanged'],'cancellation changed draft path')
            target=draft/'Selected neutral folder';require(target.resolve()==target and target.is_dir() and not any(target.iterdir()),'expected empty neutral target')
            post(button,0xf5);dlg=wait(lambda:next((w for w,c,title in rows() if c=='#32770' and title=='Папка черновиков' and t.owner(w,4)==prefs and t.visible(w)),None));own(dlg);found=[]
            @t.CB
            def find_filename(w,_):
                pid=d();cn=C.create_unicode_buffer(32)
                if t.pidof(w,C.byref(pid))==p.tid and pid.value==p.pid and t.visible(w) and a(u,'GetDlgCtrlID',i,h)(w)==1152:
                    t.cls(w,cn,32)
                    if cn.value=='Edit':found.append(w)
                return 1
            a(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(dlg,find_filename,0);require(len(found)==1,'unambiguous filename edit required');own(found[0]);value=C.create_unicode_buffer(str(target));t.msg(found[0],12,0,C.addressof(value));confirm=t.child(dlg,1);own(confirm);post(confirm,0xf5);wait(lambda:not t.visible(dlg));draft=target;expected=str(draft).encode('utf-16le');wait(lambda:config.read_bytes()==expected);ed=t.child(prefs,20);own(ed);value=C.create_unicode_buffer(512);t.msg(ed,13,512,C.addressof(value));require(value.value==str(target),'edit not updated');report['picker_accept']={'dialog':dlg,'filename_edit':found[0],'confirm':confirm,'config_utf16le_exact':True,'settings_edit_exact':True,'target_leaf':target.name};screenshot('settings-selected',prefs,'posted IDOK in owned folder picker with empty neutral destination')
        nav=report['navigation']={};edit=t.child(prefs,20);own(edit)
        try:
            # Real EDIT handler on its own thread sets focus on an addressed client click.
            post(edit,0x201,1,(8<<16)|8);post(edit,0x202,0,(8<<16)|8);wait(lambda:target_focus()['focus']==edit);nav['edit_focused']=True
            for vk,label in [(0x24,'home'),(0x23,'end')]:
                post(edit,0x100,vk);post(edit,0x101,vk);pos=0 if label=='home' else len(str(draft));wait(lambda:(t.msg(edit,0xb0)&65535)==pos)
                buf=C.create_unicode_buffer(512);t.msg(edit,13,512,C.addressof(buf));nav[label]={'caret':pos,'full_path':buf.value==str(draft)};screenshot('path-'+label,prefs,'posted VK_'+label.upper()+' to focused readonly edit')
            post(edit,0x100,9);post(edit,0x101,9);button=t.child(prefs,21);wait(lambda:target_focus()['focus']==button);nav['tab_to_choose']=True;screenshot('focus-tab',prefs,'posted VK_TAB via candidate dialog message loop')
            # Posted modifier messages do not set GetKeyState(VK_SHIFT); do not fake a physical chord.
            post(button,0x100,0x10);post(button,0x100,9);post(button,0x101,9);post(button,0x101,0x10);wait(lambda:target_focus()['focus']!=button);nav['posted_shift_tab_returned_to_edit']=target_focus()['focus']==edit
            screenshot('focus-posted-chord',prefs,'posted Shift/Tab sequence; compare observed focus')
        except (OSError,RuntimeError) as err:nav['error']=str(err)
        try:
            post(host,0x312,1,(90<<16)|10);wait(lambda:t.visible(panel));button=t.child(panel,15);post(button,0xf5)
            popup=wait(menu);nav['settings_visible_with_other_window_active']=bool(t.visible(prefs) and target_focus()['active']==panel);post(popup,0x100,27);wait(lambda:not menu() and not target_focus()['menu_owner'])
        except RuntimeError:nav['other_window_focus']='not observed'
        own(prefs);iconic=a(u,'IsIconic',i,h);show=a(u,'ShowWindowAsync',i,h,i)
        show(prefs,6);wait(lambda:iconic(prefs));show(prefs,9);wait(lambda:not iconic(prefs) and t.visible(prefs));report['hwnd_minimize_restore']=True
        if config.is_file() and config.read_bytes()==expected:
            post(t.child(prefs,22),0xf5);wait(lambda:not config.exists() or config.read_bytes()==b'');buf=C.create_unicode_buffer(256);t.msg(edit,13,256,C.addressof(buf));report['disabled_folder']={'empty_config':True,'label':buf.value};screenshot('settings-disabled',prefs,'posted BM_CLICK to disable folder; ordinary settings HWND after restore')
        post(prefs,0x10);report['surfaces']['settings']['closed_by_wm_close']=bool(wait(lambda:not t.visible(prefs)))
        if not t.visible(panel):post(host,0x312,1,(90<<16)|10);wait(lambda:t.visible(panel))
        for label,control in [('color',15),('shape',22)]:
            try:
                if not t.visible(panel):post(host,0x312,1,(90<<16)|10);wait(lambda:t.visible(panel))
                btn=t.child(panel,control);own(btn);require(a(u,'IsWindowEnabled',i,h)(btn),'disabled panel button');report['surfaces'][label]={'focus_before':target_focus()};post(btn,0xf5);w=wait(menu);screenshot(label,w,'posted BM_CLICK to owned panel button '+str(control))
                try:report['surfaces'][label]['msaa_items']=msaa_menu(w)
                except (RuntimeError,OSError) as err:report['surfaces'][label]['msaa_error']=str(err)
                post(w,0x100,27);report['surfaces'][label]['closed_by_posted_escape']=bool(wait(lambda:not menu()));report['surfaces'][label]['menu_tracking_ended']=bool(wait(lambda:not target_focus()['menu_owner']));report['surfaces'][label]['focus_after']=target_focus()
            except (RuntimeError,OSError) as e:report['surfaces'].setdefault(label,{})['action_error']=str(e)
        if not skip_tray and 'image' not in report['surfaces'].get('tray',{}) and not menu():
            own(host);require(host in [w for w,_,_ in rows()],'not on probe desktop')
            for event,label in ((0x401,'NIN_KEYSELECT'),(0x7b,'WM_CONTEXTMENU')):
                observed_callback(event,label)
                try:w=wait(menu)
                except RuntimeError:report.setdefault('tray_retries',[]).append([label,'no application menu']);continue
                screenshot('tray',w,'posted tray callback '+label);post(w,0x100,27);wait(lambda:not menu());break
            if zero_host and 'image' not in report['surfaces']['tray']:
                own(host);geom=W.RECT();require(host in [w for w,_,_ in rows()] and not t.visible(host) and a(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(host,C.byref(geom)) and geom.left==geom.right and geom.top==geom.bottom and a(u,'GetWindowLongW',C.c_long,h,i)(host,-20)&0x80,'unexpected host geometry/style')
                try:
                    a(u,'ShowWindowAsync',i,h,i)(host,4);wait(lambda:t.visible(host));observed_callback(0x401,'shown zero-size host, diagnostic NIN_KEYSELECT');w=wait(menu);screenshot('tray-shown-host',w,'shown 0x0 tool host only, posted callback; not shell route');post(w,0x100,27);wait(lambda:not menu())
                except RuntimeError as err:report['shown_host_error']=str(err)
                finally:own(host);a(u,'ShowWindowAsync',i,h,i)(host,0);wait(lambda:not t.visible(host));report['host_restored_hidden']=True
    finally:
        (out/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')
        if p.handle:
            if t.waitproc(p.handle,0)==258:a(k,'TerminateProcess',i,h,d)(p.handle,1);t.waitproc(p.handle,3000)
            t.close(p.thread);t.close(p.handle)
        if fixture:t.post(fixture[0],0x10,0,0);fixture[1].join(3)
        bind(original);a(u,'CloseDesktop',i,h)(desk)
    require(all(report['surfaces'].get(s,{}).get('image') for s in (('settings','color','shape') if skip_tray else ('settings','tray','color','shape'))),'missing pixel evidence; see report')


if __name__=='__main__':
    cli=argparse.ArgumentParser();cli.add_argument('exe',type=Path);cli.add_argument('sha');cli.add_argument('out',type=Path);cli.add_argument('--zero-host',action='store_true');cli.add_argument('--names-only',action='store_true');cli.add_argument('--skip-tray',action='store_true');opt=cli.parse_args();run(opt.exe,opt.sha,opt.out,opt.zero_host,opt.names_only,opt.skip_tray)
