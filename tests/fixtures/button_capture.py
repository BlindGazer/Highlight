"""Neutral in-process native BUTTON fixture. Never capture a desktop or its parent window."""
import ctypes as C
from ctypes import wintypes as W
import os,sys,uuid
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from probe_acceptance_windows import frame,api,U,K,H,I,D,require
import check_windows_lifecycle as t


def run():
    name='HighlightControl'+uuid.uuid4().hex
    desk=api(U,'CreateDesktopW',H,W.LPCWSTR,H,H,D,D,H)(name,None,None,0,511,None);require(desk,'desktop')
    tid=K.GetCurrentThreadId();orig=api(U,'GetThreadDesktop',H,D)(tid);switch=api(U,'SetThreadDesktop',I,H);require(switch(desk),'binding')
    make=api(U,'CreateWindowExW',H,D,W.LPCWSTR,W.LPCWSTR,D,I,I,I,I,H,H,H,H);parent=btn=None
    try:
        parent=make(0,'STATIC','Neutral fixture',0x90000000,0,0,240,100,None,None,None,None);require(parent,'parent')
        btn=make(0,'BUTTON','Select Folder',0x50000000,10,10,130,32,parent,1,None,None);require(btn,'button')
        def own(h):
            p=D();require(h==btn and t.pidof(h,C.byref(p))==tid and p.value==os.getpid() and t.child(parent,1)==btn,'identity')
        out=Path(__file__).resolve().parents[2]/'target/acceptance-evidence/3.3/button-fixture';out.mkdir(exist_ok=True,parents=True)
        for method in ('WM_PRINTCLIENT','WM_PRINT'):
            imgs=[]
            for text in ('Select Folder','Cancel','Select Folder'):
                api(U,'SetWindowTextW',I,H,W.LPCWSTR)(btn,text);imgs.append(frame(btn,own,method))
            a,b,c=[x.tobytes() for x in imgs];require(a!=b and a==c,method+' insensitive');imgs[0].save(out/(method+'.png'));print(method,'positive',flush=True)
    finally:
        if parent:api(U,'DestroyWindow',I,H)(parent)
        switch(orig);api(U,'CloseDesktop',I,H)(desk)
if __name__=='__main__':run()
