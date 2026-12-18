// Обзор по умолчанию. Утверждённые листы 3.4-r3 доступны через ?view=approved.
if (!view || view === 'controls') {
  const params = new URLSearchParams(location.search);
  const tr = (ru,en=copy[ru]) => ui === 'en' ? en : ru;
  const root = document.querySelector('main');
  root.id = 'atlas'; root.lang = 'ru';
  document.title = 'Highlight · 3.6.1-r3';
  const pages = {
    overview:'Макеты контролов', tools:'Панель', colors:'Цвет', widths:'Толщина', shape:'Фигуры', canvas:'Холст', compare:'Сравнение',
    dim:'Затемнение', tips:'Подсказки', fit:'Тесная раскладка', tray:'Трей', settings:'Настройки',
    drafts:'Галерея', capture:'Снимки', alerts:'Ошибки настроек', notices:'Уведомления', matrix:'Матрица'
  };
  const titles = {
    pen:'Перо — непрозрачный штрих', marker:'Маркер — полупрозрачное выделение', rect:'Прямоугольник', oval:'Эллипс',
    style:'Контур и заливка фигуры', color:'Цвет', width:'Толщина', dim:'Затемнение', cam:'Сделать снимок экрана (Win+Shift+S)'
  };
  const tools = Object.keys(titles), inks = ['var(--neutral)','#ca3538','#d68b04','#278345','#2469bf'];
  const sizes = [2,4,8], sizeNames = ['Тонкая','Средняя','Толстая'];
  const shapeNames = ['Пунктирный','Сплошной','Полупрозрачная','Сплошная','Без заливки'];
  const path = 'C:\\Demo\\Drafts\\Highlight';
  const all = [];
  const add = (page,id,name,state={}) => all.push({page,id,name,...state});
  const states = {hover:'наведение',pressed:'нажатие',focus:'фокус'};
  function interactions(page,base,items,props={}) {
    for (const [target,label] of Object.entries(items)) {
      for (const [effect,action] of Object.entries(states))
        add(page,`${base}-${target}-${effect}`,`${label} · ${action}`,{...props,target,effect});
    }
  }
  add('canvas','C1','До выхода · штрих и фигура',{ink:'both',color:1});
  add('canvas','C2','Режим закрыт · только документ',{bare:true});
  add('canvas','C3','Повторный вход · первый кадр, история пуста',{color:1});
  add('canvas','C4','После смены цвета · новый штрих без прежней фигуры',{ink:'pen',color:4});
  for (const tool of ['pen','marker']) for (const width of [2,8]) for(const live of [true,false])
    add('canvas',`C-${tool}-${width}-${+live}`,`${titles[tool]} · ${width} DIP · ${live?'движение':'после отпускания'}`,{tool,ink:tool,width,live,color:1});
  add('canvas','C5','Смена темы · готовый след не перекрашивается, будущий цвет автоматический',{ink:'pen',night:true});
  add('tools','T0','Покой · автоцвет, 4 DIP');
  tools.slice(0,4).forEach((tool,i)=>add('tools',`T${i+1}`,`${titles[tool]} · выбор до отвода мыши`,{tool,target:tool,effect:'hover'}));
  interactions('tools','T',titles,{h:110});
  add('colors','P0','Палитра · автоматический',{pop:'color'});
  inks.forEach((_,color)=>{
    add('colors',`P${color+1}`,`${swatchNames[color]} · после выбора`,{color,h:110});
    if(color) add('colors',`P${color+1}a`,`${swatchNames[color]} · повторное открытие`,{color,pop:'color'});
  });
  add('colors','P6','Цвет в тон кнопки · контрастная граница',{color:'var(--card)',h:110});
  add('colors','P7','Произвольный RGB #8151BB · обе темы',{color:'#8151bb',h:110});
  add('colors','P8','Текущий RGB вне пяти образцов',{color:'#8151bb',pop:'color',target:'custom',effect:'focus'});
  add('colors','P9','Свой цвет… · два маршрута',{pop:'custom'});
  const eyedropScene={ink:'marker',tool:'marker',h:310,source:'#c08040'};
  add('colors','P10','Пипетка · выберите квадрат документа или нажмите Esc',{...eyedropScene,pop:'drop'});
  add('colors','P11','P10 → выбор квадрата · #C08040 для следующего штриха',{...eyedropScene,color:eyedropScene.source});
  add('colors','P12','P10 → Esc · автоцвет сохранён, фокус на цвете',{...eyedropScene,target:'color',effect:'focus',tip:'color'});
  interactions('colors','P',{...Object.fromEntries(swatchNames.map((n,i)=>['s'+i,n])),custom:'Свой цвет…'},{pop:'color',color:1});
  interactions('colors','P',{rgb:'Выбрать RGB…',drop:'Пипетка с экрана'},{pop:'custom'});
  sizes.forEach((width,i)=>{
    add('widths',`W${width}`,`${sizeNames[i]} · ${width} DIP`,{width,h:110});
    add('widths',`W${width}a`,`${width} DIP · один выбор`,{width,pop:'width'});
  });
  interactions('widths','W',Object.fromEntries(sizeNames.map((n,i)=>['w'+i,n])),{pop:'width'});
  for (const outline of [0,1]) for (const fill of [2,3,4]) {
    const tool = outline?'oval':'rect';
    add('shape',`S${outline}${fill}`,`${shapeNames[outline]} / ${shapeNames[fill]}`,{pop:'style',tool,outline,fill});
    add('shape',`S${outline}${fill}a`,`На документе · ${shapeNames[outline]} / ${shapeNames[fill]}`,{ink:tool,tool,outline,fill,color:4});
  }
  for(const tool of ['rect','oval']) add('shape',`S-${tool}`,`${titles[tool]} · ПКМ / Shift+F10`,{tool,pop:'style',anchor:tool,target:'f1',effect:'focus'});
  interactions('shape','S',Object.fromEntries(shapeNames.map((n,i)=>['f'+i,n])),{pop:'style',tool:'rect'});
  for(const level of [0,30,60]) for(const focus of [false,true])
    add('dim',`D${level}${focus?'f':''}`,`${level}% · ${focus?'клавиатура':'мышь'}`,{level,pop:'dim',target:'track',effect:focus?'focus':'',ink:'pen'});
  add('dim','D-off','ПКМ · временно выключено, сохранено 30%',{off:true,level:30,ink:'pen'});
  add('dim','D-on','Повторная ПКМ · восстановлено 30%',{level:30,ink:'pen'});
  interactions('dim','D',{track:'Бегунок'},{level:30,pop:'dim'});
  for (const key of tools) for(const bottom of [false,true]) for(const effect of ['hover','focus'])
    add('tips',`H-${key}-${+bottom}-${effect}`,`${titles[key]} · ${bottom?'над':'под'} рядом · ${states[effect]}`,{target:key,tip:key,effect,bottom,w:392,h:110,night:bottom});
  add('fit','F1','800 px при 225% · 9 команд, 348 DIP',{w:800/2.25,h:150,target:'cam',tip:'cam',effect:'focus'});
  add('fit','F2','800 px при 225% · выбор цвета',{w:800/2.25,pop:'color',target:'s4',effect:'focus'});
  add('fit','F864','864 px при 225% · полный ряд',{w:384,h:110});
  add('fit','F783','783 px при 225% · компактный ряд',{w:348,h:110});
  add('fit','F782','782 px при 225% · фокус на «Ещё»',{w:782/2.25,h:302,tip:'more',target:'more',effect:'focus'});
  const narrow={w:701/2.25,h:248,pop:'more',effect:'focus',target:'more-cam'};
  add('fit','F702','702 px · камера ещё на панели',{...narrow,w:312,target:'more-style'});
  add('fit','F701','701 px · камера последняя в меню',{...narrow});
  add('fit','F701-in','Сужение · фокус с камеры на «Ещё»',{...narrow,pop:null,target:'more'});
  add('fit','F702-out','Расширение · фокус вернулся на камеру',{w:312,h:162,target:'cam',effect:'focus'});
  add('fit','F783-out','Без выбора · фокус с «Ещё» на стиль',{w:348,h:162,target:'style',effect:'focus'});
  for(const off of [true,false])add('fit',off?'F701-off':'F701-on',off?'ПКМ в меню · вуаль выключена':'Повторная ПКМ · вуаль снова 30%',{...narrow,level:30,off,target:'more-dim'});
  add('fit','F500','500 px · эллипс и прямоугольник в меню',{...narrow,w:500/2.25,h:304,target:'more-oval'});
  add('fit','F500-oval','После выбора эллипс на панели',{w:500/2.25,h:162,tool:'oval',target:'oval',effect:'focus'});
  add('fit','F3','Меньше 348 DIP · «Ещё»',{w:320,h:110});
  interactions('fit','F',{more:'Ещё'},{w:320,h:110});
  interactions('fit','F',{'more-style':'Ещё / Стиль фигуры','more-dim':'Ещё / Затемнение'},{w:320,pop:'more'});
  add('fit','F-off','Ещё · затемнение выключено',{w:320,pop:'more',off:true});
  add('fit','F4','«Ещё» · стиль фигуры и затемнение',{w:320,pop:'more',target:'more-dim',effect:'focus'});
  add('fit','F5','Из «Ещё» · затемнение',{w:320,pop:'dim',anchor:'more',target:'track',effect:'focus'});
  const rectangle={tool:'rect',fill:2,effect:'focus',outline:1};
  add('fit','F6','Прямоугольник · из «Ещё» открыт стиль',{...rectangle,w:320,pop:'style',anchor:'more',outline:0,target:'f0'});
  add('fit','F7','Повторное открытие после выбора · сплошной контур, прежняя заливка',{...rectangle,w:320,pop:'style',anchor:'more',target:'f1'});
  add('fit','F8','После расширения · фокус вернулся на стиль, выбран прямоугольник',{...rectangle,w:384,h:302,target:'style'});
  add('fit','F8-open','Открытие с панели · сплошной контур и полупрозрачная заливка сохранены',{...rectangle,w:384,pop:'style',target:'f1'});
  for(const pop of ['style','dim']) {
    const box={w:500/2.25,h:328,level:30,effect:'focus',anchor:'more'};
    const heading=pop==='style'?'Стиль':'Затемнение';
    add('fit','F500-'+pop,`500 px · ${heading} из «Ещё»`,{...box,pop,target:pop==='style'?'f4':'track'});
    add('fit','F500-'+pop+'-back',`Esc · возврат к «${heading}»`,{...box,pop:'more',target:'more-'+pop});
  }
  for(const px of [325,220]) add('fit',`F${px}`,`Высота ${px} px при 225% · палитра сбоку`,{w:636,h:px/2.25,side:true,pop:'color',target:'s4',effect:'focus'});
  for(const end of [false,true]) add('fit',`F-low-${+end}`,`800 × 220 при 225% · ${end?'нижняя команда':'цвета'}`,{w:800/2.25,h:220/2.25,low:true,end,pop:'color',target:end?'custom':'s0',effect:'focus'});
  add('tray','R0','Трей · меню без предварительного выбора');
  interactions('tray','R',{settings:'Настройки',exit:'Выход'});
  add('settings','A0','Обычное окно · папка доступна');
  add('settings','A1','Развёрнуто · восстановление вместо разворачивания',{max:true});
  add('settings','A2','Окно восстановлено · прежний размер');
  add('settings','A3','Длинный путь · перенос без потери символов',{long:true,w:360});
  add('settings','A4','Папка отключена',{folder:'off'});
  add('settings','A5','Операция выполняется · кнопки временно недоступны',{busy:true});
  add('settings','A6','Корзина · подсказка',{target:'trash',effect:'hover',trashTip:true});
  add('settings','A7','Мало высоты · верх прокручиваемой области',{limit:340});
  add('settings','A8','Мало высоты · фокус на флажке после прокрутки',{limit:340,end:true,target:'tick',effect:'focus'});
  interactions('settings','A',{min:'Свернуть',max:'Развернуть',close:'Закрыть',choose:'Изменить',disable:'Отключить',trash:'Корзина'});
  interactions('settings','A-full',{min:'Свернуть',restore:'Восстановить',close:'Закрыть'},{max:true});
  interactions('settings','A-off',{choose:'Выбрать папку'},{folder:'off'});
  add('drafts','G0','Пусто · корзина недоступна',{count:0});
  for(const [cols,w] of [[3,518],[2,352],[1,264]]) add('drafts',`G${cols}`,`${cols} кол. · вписывание целиком`,{w,target:'tile0',effect:'focus'});
  add('drafts','G4','Два разных файла после перезапуска',{count:2});
  add('drafts','G5','Очистка · безопасный выбор',{confirm:true,target:'cancel',effect:'focus'});
  interactions('drafts','G',{erase:'Удалить',cancel:'Отмена'},{confirm:true});
  interactions('drafts','G',{tile0:'Миниатюра'});
  add('capture','K0','По умолчанию · выключено');
  add('capture','K1','Включено · не меняет черновики',{checked:true});
  for (const checked of [false,true]) interactions('capture',`K${+checked}`,{tick:checked?'Флажок включён':'Флажок снят'},{checked});
  for(const requested of [true,false]) {
    const prefix=requested?'K-on':'K-off', action=requested?'Включение':'Выключение';
    for(const compact of [false,true]) {
      const box={requested,w:compact?352:518,count:2,effect:'focus'};
      for(const failure of ['rollback','mixed']) {
        const props={...box,checked:!requested,failure,target:'retry'};
        add('capture',`${prefix}-${failure}${compact?'-narrow':''}`,`${action} · ${failure==='mixed'?'результат неизвестен':'возврат к прежнему значению'}${compact?' · узкое окно':''}`,props);
      }
      if(!compact)add('capture',`${prefix}-mixed-reopen`,`${action} · настройки открыты заново, результат по-прежнему неизвестен`,{...box,failure:'mixed',target:'retry'});
      add('capture',`${prefix}-done${compact?'-narrow':''}`,`${action} · повтор успешен${compact?' · узкое окно':''}`,{...box,checked:requested,target:'tick'});
    }
  }
  for(const effect of ['hover','pressed'])add('capture','K-retry-'+effect,`Повторить · ${states[effect]}`,{failure:'mixed',requested:false,target:'retry',effect,count:2});
  const alerts = [
    ['Не удалось открыть папку','Проверьте доступ или выберите другую папку.'],
    ['Не удалось открыть папку',tr('Папка не найдена. Выберите другую папку.','The folder wasn’t found. Choose another folder.')],
    [tr('Не удалось прочитать путь папки','Couldn’t read the saved folder path'),'Проверьте доступ или выберите другую папку.'],
    [tr('Не удалось сохранить настройки','Couldn’t save settings'),tr('Нет доступа к папке настроек. Проверьте разрешения и повторите.','The settings folder can’t be accessed. Check permissions and try again.')],
    [tr('Не удалось открыть черновик','Couldn’t open the draft'),tr('Файл недоступен. Проверьте доступ к нему и приложение для изображений.','The file is unavailable. Check file access and the default image app.')],
    [tr('Не удалось удалить черновики','Couldn’t delete drafts'),tr('Два файла заняты. Закройте их и повторите удаление.','Two files are in use. Close them and try deleting again.')],
    [tr('Не удалось сохранить настройки','Couldn’t save settings'),tr('Выберите папку вне служебного каталога Highlight. Предыдущий выбор не изменён.', 'Choose a folder outside Highlight’s state directory. Your previous selection hasn’t changed.')]
  ];
  alerts.forEach((alert,i)=>add('alerts','E'+i,['Нет доступа','Папка не найдена','Путь не прочитан','Сохранение настроек','Открытие файла','Частичное удаление · осталось два','Служебный каталог'][i],{alert,folder:i===2?'unknown':i<2?'unavailable':'on',count:i===5?2:6}));
  const notices = [
    ['Не удалось запустить Highlight','Перезапустите приложение. Если ошибка повторится, обратитесь в поддержку.'],
    ['Сочетание клавиш занято','Другое приложение или Windows уже использует Ctrl+Win+Z. Освободите сочетание и перезапустите Highlight.'],
    ['Не удалось открыть «Ножницы»','Попробуйте вызвать «Ножницы» сочетанием Win+Shift+S.'],
    [tr('Не удалось включить сочетание клавиш','Couldn’t enable the keyboard shortcut'),tr('Перезапустите Highlight, чтобы повторить регистрацию Ctrl+Win+Z.','Restart Highlight to try registering Ctrl+Win+Z again.')],
    [tr('Не удалось прочитать настройки','Couldn’t read the settings'),tr('Использованы настройки по умолчанию. Проверьте доступ к папке настроек.','Default settings are in use. Check permissions for the settings folder.')],
    [tr('Не удалось открыть настройки','Couldn’t open Settings'),tr('Повторите команду из меню трея.','Try the command again from the tray menu.')],
    [tr('Не удалось восстановить значок','Couldn’t restore the tray icon'),tr('Перезапустите Highlight.','Restart Highlight.')],
    [tr('Не удалось открыть меню Highlight','Couldn’t open the Highlight menu'),tr('Повторите попытку через значок Highlight. Если ошибка повторится, перезапустите приложение.','Try opening the menu from the Highlight icon again. If the problem persists, restart the app.')],
    [tr('Не удалось показать команды разметки','Couldn’t show the markup controls'),tr('Нажмите Ctrl+Win+Z, чтобы снова открыть разметку.','Press Ctrl+Win+Z to open markup again.')],
    [tr('Не удалось открыть меню разметки','Couldn’t open the markup menu'),tr('Повторите попытку с панели разметки.','Try again from the markup toolbar.')],
    [tr('Не удалось включить пипетку','Couldn’t start the eyedropper'),tr('Попробуйте снова открыть пипетку из палитры.','Try opening the eyedropper from the palette again.')],
    [tr('Не удалось выбрать цвет документа','Couldn’t sample the document color'),tr('Снова включите пипетку и выберите точку на документе.','Turn on the eyedropper and select a point on the document again.')],
    [tr('Не удалось открыть выбор RGB','Couldn’t open the RGB picker'),tr('Попробуйте снова выбрать RGB. Текущий цвет не изменён.','Try opening the RGB picker again. The current color is unchanged.')],
    [tr('Не удалось открыть разметку','Couldn’t open markup'),tr('Не удалось подготовить или показать слои разметки. Нажмите Ctrl+Win+Z, чтобы повторить попытку.','The markup layers couldn’t be prepared or shown. Press Ctrl+Win+Z to try again.')],
    [tr('Не удалось изменить затемнение','Couldn’t change dimming'),tr('Повторите попытку с панели разметки.','Try again from the markup toolbar.')],
    [tr('Не удалось сохранить настройки','Couldn’t save settings'),tr('Уровень затемнения не записан. Проверьте доступ и свободное место в папке настроек, затем повторите попытку.','The dimming level wasn’t saved. Check permissions and free space in the settings folder, then try again.')],
    ['Не удалось сохранить черновик','Нет доступа к папке. Проверьте разрешения и повторите сохранение. Разметка не потеряна.'],
    ['Не удалось сохранить черновик',tr('На диске нет свободного места. Освободите место и повторите сохранение. Разметка не потеряна.','The drive is out of space. Free up space and try saving again. Your markup is still here.')],
    ['Не удалось сохранить черновик',tr('Не удалось получить изображение экрана. Повторите сохранение. Разметка не потеряна.','The screen image couldn’t be captured. Try saving again. Your markup is still here.')],
    ['Не удалось сохранить черновик',tr('Не удалось записать черновик. Проверьте, что папки черновиков и настроек доступны для записи, затем повторите сохранение. Разметка не потеряна.','The draft couldn’t be written. Check that the draft and settings folders are writable, then try saving again. Your markup is still here.')]
  ];
  notices.forEach(([title],notice)=>add('notices','N'+notice,title,{notice,target:notice===2?'back':'dismiss',effect:'focus'}));
  interactions('notices','N',{dismiss:'Закрыть'},{notice:1});
  interactions('notices','N',{back:'Вернуться к рисунку',leave:'Закрыть разметку'},{notice:2});

  // Общие строительные блоки, включая доступные имена кнопок без видимой подписи.
  const text = s => tr(s,s in copy ? copy[s] : s);
  const state = (s,k) => s.target===k ? s.effect : '';
  const button = (s,k,cls,label,inside=text(label),attrs='') => btn(`${cls} ${state(s,k)}`,text(label),inside,`data-key="${k}" ${attrs}`);
  const mark = on => `<span class="check" aria-hidden="true">${on?'✓':''}</span>`;
  const row = (s,k,name,part,on) => button(s,k,`row ${on?'selected':''}`,name,mark(on)+part+text(name),`aria-pressed="${on}"`);
  const line = width => `<span class="line" style="height:${width}px"></span>`;
  const chip = color => `<span class="chip" style="--sample:${inks[color]??color}"></span>`;
  const tip = label => `<div class="popup tip" role="tooltip">${text(label)}</div>`;
  const rule = '<div class="rule" role="separator"></div>';
  function commands(s) {
    if(s.w>=348)return {visible:tools,hidden:[]};
    const visible=tools.slice(0,4),hidden=['style','dim'];
    if(s.w<312) {
      hidden.push('cam');
      for(let width=267;width>s.w && visible.length>1;width-=36){
        const i=visible.findLastIndex(k=>k!==s.tool);
        hidden.push(...visible.splice(i,1));
      }
    }
    visible.push('color','width','more');
    if(s.w>=312)visible.push('cam');
    return {visible,hidden};
  }
  function content(s) {
    const {pop,level,width,color,outline,fill}=s;
    if(s.tip) return tip(s.tip==='more'?tr('Ещё','More'):titles[s.tip]);
    if(pop==='color') return `<div class="popup palette" aria-label="${tr('Палитра')}"><div class="swatches">${swatchNames.map((name,i)=>button(s,'s'+i,'sample '+(color===i?'selected':''),name,chip(i),`aria-pressed="${color===i}"`)).join('')}</div>${button(s,'custom','row custom '+(typeof color==='string'?'selected':''),'Свой цвет…',ico('drop')+tr('Свой цвет…')+(typeof color==='string'?mark(true):''))}</div>`;
    if(pop==='custom') return `<div class="popup menu">${button(s,'rgb','row','Выбрать RGB',ico('color')+tr('Выбрать RGB…'))}${button(s,'drop','row','Пипетка с экрана',ico('drop')+tr('Пипетка с экрана'))}</div>`;
    if(pop==='drop') return `<div class="popup eyedrop" tabindex="-1" role="status"><strong>${tr('Выберите точку на документе')}</strong><p class="hint">${tr('Щелчок — взять исходный цвет. Esc — отменить выбор.')}</p></div>`;
    if(pop==='width') return `<div class="popup menu">${sizes.map((n,i)=>row(s,'w'+i,sizeNames[i],line(n),width===n)).join('')}</div>`;
    if(pop==='style') return `<div class="popup menu shape">${shapeNames.map((name,i)=>(i===0?`<div class="group">${tr('Контур')}</div>`:i===2?`${rule}<div class="group">${tr('Заливка')}</div>`:'')+row(s,'f'+i,name,i<2?'':`<span class="fill ${['hatch','solid',''][i-2]}"></span>`,i===outline||i===fill)).join('')}</div>`;
    if(pop==='dim') return `<div class="popup dimmer"><div class="level"><strong>${tr('Затемнение')}</strong><span>${level}%</span></div><div role="slider" tabindex="0" class="track ${state(s,'track')}" aria-label="${tr('Затемнение')}" aria-valuemin="0" aria-valuemax="60" aria-valuenow="${level}" style="--p:${level/60*100}%"><div class="rail"><i class="knob"></i></div></div></div>`;
    if(pop==='more') return `<div class="popup menu">${commands(s).hidden.map(k=>button(s,'more-'+k,'row',titles[k],`<span class="value ${s.off&&k==='dim'?'off':''}">${ico(k)}</span>`+tr(titles[k]))).join('')}</div>`;
    return '';
  }
  function bar(s) {
    const keys=commands(s).visible;
    return `<div class="toolbar" role="toolbar" aria-label="${tr('Панель разметки')}">${keys.map((k,i)=>{
      const label=k==='more'?tr('Ещё','More'):titles[k];
      const value=k==='color'?chip(s.color):k==='width'?line(s.width):'';
      const icon=value?`<span class="value">${value}</span>`:k==='more'?'<svg width="24" height="24" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/></svg>':ico(k);
      const open=s.anchor===k && s.pop;
      const cls=[k===s.tool?'selected':'',open?'pressed':'',k==='cam'?'camera':'',k==='dim'&&s.off?'off':''].join(' ');
      return (k==='cam'||k==='style'||(k==='color'&&!keys.includes('style'))?'<span class="divider"></span>':'')+button(s,k,'tool '+cls,label,icon,tools.slice(0,4).includes(k)?`aria-pressed="${s.tool===k}"`:k==='cam'?'':`aria-expanded="${!!open}"`);
    }).join('')}</div>`;
  }
  function documentScene(s) {
    const source=s.source?`<span class="source-square" style="background:${s.source}"></span>`:'';
    const paper=`<div class="paper"><div class="document">${source}<b>${tr('План встречи','Meeting agenda')}</b><p>${tr('Обсуждение проекта','Design review')}<span>10:00</span></p><p>${tr('Согласование сроков','Timeline')}<span>10:30</span></p><p>${tr('Следующие шаги','Next steps')}<span>11:00</span></p></div></div>`;
    if(!s.ink) return paper;
    const box=s.ink==='oval'?'<ellipse cx="104" cy="50" rx="99" ry="20"':'<rect x="4" y="32" width="200" height="36"';
    const shape = `${box} fill="#2469bf" fill-opacity="${[.16,1,0][s.fill-2]}" stroke="#2469bf" stroke-width="3" ${s.outline?'':'stroke-opacity=".7" stroke-dasharray="6 5"'}/>`;
    const curve=`<path d="M12 106 Q40 57 92 89 C156 124 187 24 133 49 C95 68 167 113 228 62 ${s.live?'':'Q268 25 298 63'}" stroke="${s.id==='C4'?'#2469bf':'#ca3538'}" opacity="${s.ink==='marker' ? .42 : 1}" stroke-width="${s.width}" stroke-linecap="round" fill="none"/>`;
    return paper+`<svg class="ink" viewBox="0 0 320 150" aria-hidden="true">${['both','oval','rect'].includes(s.ink)?shape:''}${['both','marker','pen'].includes(s.ink)?curve:''}</svg>`;
  }
  function scene(item) {
    const s={w:518,h:item.pop==='style'?302:item.pop?204:250,level:12,color:0,width:4,tool:'pen',outline:0,fill:2,...item};
    s.anchor=s.anchor??s.tip??(['drop','custom'].includes(s.pop)?'color':s.pop);
    return `<div class="scene ${s.w<384?'compact':''} ${s.night?'night':''} ${s.h<170?'shallow':''}" style="width:${s.w}px;height:${s.h}px;--veil:${s.off||s.bare?0:s.level/100}" data-anchor="${s.anchor||''}">${documentScene(s)}${s.bare?'':bar(s)+content(s)}</div>`;
  }
  function position(frame,s) {
    const scene=frame.querySelector('.scene'), toolbar=frame.querySelector('.toolbar');
    if(!toolbar) return;
    const popup=scene.querySelector('.popup'), w=scene.getBoundingClientRect().width, h=scene.getBoundingClientRect().height;
    const left=s.side?12:(w-toolbar.offsetWidth)/2;
    const y=s.side?(h-toolbar.offsetHeight)/2:s.low?1:s.bottom?h-toolbar.offsetHeight-6:6;
    toolbar.style.left=left+'px'; toolbar.style.top=y+'px';
    if(!popup) return;
    const key=toolbar.querySelector(`[data-key="${scene.dataset.anchor}"]`);
    const center=left+toolbar.clientLeft+key.offsetLeft+key.offsetWidth/2;
    const gap=s.low?4:6;
    const room=s.side?h-4:(s.bottom?y:h-y-toolbar.offsetHeight)-gap-1;
    if(s.low||popup.offsetHeight>room){
      popup.style.maxHeight=room+'px'; popup.style.overflowY='auto';
      if(popup.matches('.palette'))popup.style.width='224px';
    }
    const x=s.side?left+toolbar.offsetWidth+8:Math.max(4,Math.min(center-popup.offsetWidth/2,w-popup.offsetWidth-4));
    popup.style.left=x+'px';
    const top=s.side?(h-popup.offsetHeight)/2:s.bottom?y-popup.offsetHeight-gap:y+toolbar.offsetHeight+gap;
    popup.style.top=top+'px';
  }
  function title(s) {
    const keys=[['min',tr('Свернуть','Minimize'),'M1.75 8h12.5'],s.max?['restore',tr('Восстановить','Restore'),'M5 4.5V2h9v9h-2.5 M2 5h9v9H2z']:['max',tr('Развернуть','Maximize'),'M1.75 1.75h12.5v12.5H1.75z'],['close',tr('Закрыть','Close'),'M2 2l12 12M14 2L2 14']];
    return `<div class="title caption-bar">${tr('Настройки')}<div class="title-actions">${keys.map(([k,label,d])=>button(s,k,'button caption-key',label,`<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${d}"/></svg>`)).join('')}</div></div>`;
  }
  const info=([heading,body],buttons='')=>`<div class="card message"><strong>${text(heading)}</strong><p>${text(body)}</p>${buttons?`<div class="actions">${buttons}</div>`:''}</div>`;
  function notice(s) {
    const actions=s.notice===2?button(s,'back','button',tr('Вернуться к рисунку','Return to markup'))+button(s,'leave','button',tr('Закрыть разметку','Close markup')):s.notice<16?button(s,'dismiss','button',tr('Закрыть','Close')):'';
    return `<div style="width:404px">${info(notices[s.notice],actions)}</div>`;
  }
  function folder(s) {
    const noPath=['off','unknown'].includes(s.folder), available=s.folder==='on';
    const current=s.long?'C:\\Demo\\Projects\\Highlight\\Research and design\\Archive\\2026\\Drafts':path;
    const label=noPath?'Выбрать папку':'Изменить';
    const choose=button(s,'choose','button',label,tr(label),s.busy?'disabled':'');
    const disable=button(s,'disable','button','Отключить папку',tr('Отключить'),s.busy||noPath?'disabled':'');
    const trash=button(s,'trash','square','Удалить все черновики',ico('trash'),s.busy||!available||!s.count?'disabled':'');
    const counter=available?tr(`Черновиков: ${s.count}`,`Drafts: ${s.count}`):'';
    const card=`<div class="card"><div class="folder">${ico('folder')}<div class="details"><strong>${tr('Папка черновиков')}</strong><small>${noPath?'':current}</small></div><div class="actions">${choose}${disable}</div></div><div class="footer"><span>${counter}</span>${trash}${s.trashTip?tip('Удалить все черновики'):''}</div></div>`;
    const tiles=draftNames.slice(0,s.count).map((name,i)=>button(s,'tile'+i,'tile',tr(name),thumbnail(i)+`<small>${tr(name)}</small>`,s.busy?'disabled':'')).join('');
    const preview=available?s.count?`<div class="grid" aria-label="${tr('Сетка черновиков')}">${tiles}</div>`:`<div class="blank">${tr('Черновиков пока нет')}</div>`:info(s.alert||['Папка отключена','Черновики не сохраняются.']);
    return `<h3>${tr('Черновики')}</h3>${card}${s.alert&&available?info(s.alert):''}<div class="preview"><h3>${tr('Предпросмотр')}</h3>${preview}</div>`;
  }
  function capture(s) {
    const mixed=s.failure==='mixed';
    const hint=tr('Если включить эту настройку, на снимках будут видны панель, палитра и подсказки. На черновики это не влияет.','When this setting is on, the toolbar, palette and tooltips appear in screenshots. Drafts are not affected.');
    const warning=mixed?tr('Не удалось подтвердить настройку. Интерфейс Highlight может попасть в снимок.','Couldn’t confirm the setting. Highlight controls may appear in screenshots.'):tr('Не удалось изменить настройку. Сохранено прежнее значение.','Couldn’t change the setting. The previous value is still in effect.');
    const retry=button(s,'retry','button',tr('Повторить','Retry'));
    const note=s.failure?`<div class="warning"><p role="alert">${warning}</p>${retry}</div>`:`<p>${hint}</p>`;
    return `<div class="capture"><h3>${tr('Снимки экрана','Screenshots')}</h3><div class="card"><div role="checkbox" tabindex="0" aria-checked="${mixed?'mixed':!!s.checked}" class="tick ${state(s,'tick')}"><i aria-hidden="true"></i>${tr('Включать интерфейс Highlight в снимки экрана','Include Highlight controls in screenshots')}</div>${note}</div></div>`;
  }
  function windowView(item) {
    const s={folder:'on',count:6,...item};
    const confirm=`<div class="card confirm-demo"><strong>${tr('Удалить все черновики?')}</strong><p>${tr('Папка:')} <bdi>${path}</bdi></p><p>${tr('Количество черновиков: 6')}</p><div class="actions">${button(s,'erase','button','Удалить')}${button(s,'cancel','button','Отмена')}</div></div>`;
    return `<div class="window" style="width:${s.w??(s.max?840:518)}px;--limit:${s.limit?s.limit+'px':'none'}">${title(s)}<div class="content">${s.confirm?confirm:folder(s)+capture(s)}</div></div>`;
  }
  function tray(s) {
    return `<div style="width:230px"><div class="popup menu">${button(s,'settings','row','Настройки',ico('settings')+tr('Настройки'))}${rule}${button(s,'exit','row','Выход',ico('exit')+tr('Выход'))}</div><div class="traybar"><span class="tray-anchor" role="img" aria-label="${tr('Значок Highlight')}"><svg viewBox="0 0 16 16"><rect width="16" height="16" rx="3" fill="#263145"/><path d="M4 12l8-8" stroke="#ffc64d" stroke-width="2.6" stroke-linecap="round"/></svg></span></div></div>`;
  }
  const frame = (s,dark) => {
    const surface=s.page==='tray'?tray:s.page==='notices'?notice:['settings','drafts','capture','alerts'].includes(s.page)?windowView:scene;
    return `<section data-id="${s.id}" class="frame theme ${dark?'dark':''}" lang="${ui}"><span class="theme-title">${ui.toUpperCase()} · ${tr(dark?'Тёмная тема':'Светлая тема')}</span>${surface(s)}</section>`;
  };
  const link = (page,id='',lang=ui) => `?view=controls&lang=${lang}&page=${page}${id?'&id='+id:''}`;
  const page=Object.hasOwn(pages,params.get('page'))?params.get('page'):'overview';
  const overview=['P2a','W4a','D30f','S-rect','F701','H-cam-1-focus','K-off-mixed','A0','G5','N2','R0','C3'];
  function preview(id,i){
    const s=all.find(v=>v.id===id);
    return `<article id="${id}"><h2><a href="${link(s.page)}">${pages[s.page]} ›</a>${s.name}</h2>${frame(s,i%2===1)}</article>`;
  }
  const selected=all.find(s=>s.page===page&&s.id===params.get('id'));
  const filtered=all.filter(s=>s.page===page&&(!selected||selected===s));
  const single = params.get('theme');
  const pair = s => `<article id="${s.id}"><h2><a href="${link(s.page,s.id)}">${s.id}</a>${s.name}</h2><div class="pair">${single==='dark'?'':frame(s,false)}${single==='light'?'':frame(s,true)}</div></article>`;
  const comparison = `<div class="references">
    <figure><img src="assets/snipping-crop.png" alt="Панель Ножниц"><strong>01 · Ножницы / Microsoft Support</strong><p>Один ряд, группы действий и отдельная отметка выбранного инструмента. В Highlight вместо двух значков видны сам цвет и толщина. Камера — команда, не режим.</p></figure>
    ${frame(all.find(s=>s.id==='D30f'),false)}
    <figure><img src="assets/photos-crop.png" alt="Настройки Photos"><strong>02 · Фотографии / Windows Latest · 08.09.2024</strong><p>Заголовки, нейтральные карточки и действия справа. В Highlight нет навигации Photos. После предпросмотра — отдельный флажок для снимков. Изначально он снят.</p><p><a href="sources.md">Источники, вырезки и движение</a></p></figure>
    ${frame(all.find(s=>s.id==='K0'),true)}
    </div>`;
  // Один основной PNG на каждую пару тем. Сначала неизменённые листы и сценарии с заданным порядком.
  const sheets={
    canvas:'C1 C2 C3 C4 C-marker-8-1 C-marker-8-0',
    tools:'T0 T2 T-marker-pressed T-rect-focus T-color-hover T-cam-focus',
    colors:'P0 P2a P6 P7 P8 P9 P10 P11 P12',
    'colors-2':'P1 P2 P3 P3a P4 P4a P5 P5a P-s0-hover P-s0-pressed P-s0-focus',
    widths:'W2 W2a W4 W4a W8 W8a',
    shape:'S02 S13 S14 S-rect S-oval',dim:'D0f D30f D60f D-off D-on',
    tips:'H-pen-0-hover H-marker-1-focus H-style-0-focus H-style-1-hover H-cam-0-focus H-cam-1-hover',
    fit:'F1 F2 F864 F783 F782 F4 F5 F6 F7 F8 F8-open F325 F220 F-low-0 F-low-1',
    overflow:'F702 F701 F701-in F702-out F783-out F701-off F701-on F500 F500-oval',
    narrow:'F500-style F500-style-back F500-dim F500-dim-back',
    tray:'R0 R-settings-hover R-exit-focus',settings:'A0 A1 A4',drafts:'G0 G3 G2 G1 G5',
    capture:'K0 K0-tick-focus K1-tick-focus',alerts:'E0 E3 E4 E5',notices:'N0 N1 N2 N15 N16 N17'
  };
  for(const dir of ['on','off'])sheets['retry-'+dir]=['rollback','mixed','mixed-reopen','done','rollback-narrow','mixed-narrow','done-narrow'].map(k=>`K-${dir}-${k}`).join(' ');
  const raster=new Map();
  for(const [sheet,ids] of Object.entries(sheets))for(const id of ids.split(' '))raster.set(id,sheet);
  for(const key of Object.keys(pages)) {
    const extra=all.filter(s=>s.page===key&&!raster.has(s.id));
    const batch=({settings:3,capture:5,drafts:5,alerts:4,shape:9,notices:8})[key]??12;
    const first=sheets[`${key}-2`]?3:2;
    extra.forEach((s,i)=>raster.set(s.id,`${key}-${first+Math.floor(i/batch)}`));
  }
  const images=({page,id})=>['ru','en'].map(l=>`<a href="sheets/${page}/controls-${raster.get(id)}-${l}.png">PNG ${l.toUpperCase()}</a>`).join(' / ');
  const matrix = `<table><thead><tr><th>Экран</th><th>Контрол и состояние</th><th>HTML · обе темы</th><th>Растр · обе темы</th></tr></thead><tbody>${all.map(s=>`<tr><td>${pages[s.page]}</td><td>${s.name}</td><td><a href="${link(s.page,s.id,'ru')}">${s.id} RU</a> / <a href="${link(s.page,s.id,'en')}">EN</a></td><td>${images(s)}</td></tr>`).join('')}</tbody></table>`;
  root.innerHTML=`<header><div class="tag">Highlight · 3.6.1-r3</div><h1>${pages[page]}</h1><p>Макет, не кадры приложения. Выбор — отметка, фокус — рамка. Цифры и названия кадров не входят в интерфейс.</p>
    <div class="filters"><label>Раздел <select id="pages">${Object.entries(pages).map(([key,name])=>`<option value="${key}" ${key===page?'selected':''}>${name}</option>`).join('')}</select></label><a href="${link(page,selected?.id,'ru')}">RU</a><a href="${link(page,selected?.id,'en')}">EN</a><a href="${link('matrix')}">Все состояния (${all.length})</a><a href="controls.md">Размеры и границы</a><a href="?view=approved&lang=${ui}">Эталон 3.4-r3</a></div>
    <nav class="sections">${Object.entries(pages).filter(([k])=>k!=='matrix').map(([k,name])=>`<a href="${link(k)}" ${k===page?'aria-current="page"':''}>${name}</a>`).join('')}
      <a href="app-icon/highlight-icon.png" lang="${ui}">${tr('Значок приложения и трея · проект','App and tray icon · draft')}</a>
    </nav>
    ${selected?`<a href="${link(page)}">Весь раздел</a>`:''}</header>${page==='overview'?`<div class="overview">${overview.map(preview).join('')}</div>`:page==='compare'?comparison:page==='matrix'?matrix:filtered.map(pair).join('')}`;
  root.querySelector('#pages').onchange=e=>location.href=link(e.target.value);
  function layout() {
    for(const svg of root.querySelectorAll('.official')) {
      const g=svg.firstElementChild,b=g.getBBox(),k=20/Math.max(b.width,b.height);
      g.setAttribute('transform',`translate(12 12) scale(${k}) translate(${-b.x-b.width/2} ${-b.y-b.height/2})`);
    }
    for(const el of root.querySelectorAll('.frame')) {
      const s=current.get(el)??all.find(v=>v.id===el.dataset.id);
      position(el,s);
      if(s.end) {const box=el.querySelector('.palette,.content');box.scrollTop=box.scrollHeight;}
    }
  }
  const current = new WeakMap();
  layout(); document.fonts.ready.then(layout);
  if(selected?.pop==='drop')root.querySelector('.eyedrop')?.focus({preventScroll:true});
  // Демонстрация клавиатурного маршрута. Изменения действуют только внутри одного кадра.
  function redraw(f,s,focus) {
    current.set(f,s);
    f.querySelector('.scene').outerHTML=scene(s);
    layout();
    if(focus)f.querySelector(focus)?.focus({preventScroll:true});
  }
  function closeMenu(f,s) {
    const fromMore=s.anchor==='more' && s.pop!=='more';
    const key=s.anchor??(['drop','custom'].includes(s.pop)?'color':s.pop);
    const focus=fromMore?(s.parentKey??'more-'+s.pop):key;
    redraw(f,{...s,pop:fromMore?'more':null,tip:null,anchor:key,target:null,end:false,parentKey:null},`[data-key="${focus}"]`);
  }
  function activate(f,key,context=false) {
    const s={...(current.get(f)??all.find(v=>v.id===f.dataset.id)),tip:null,target:null,end:false};
    // Сохраняем размер рабочей области при раскрытии, не перестраиваем ряд.
    s.h=f.querySelector('.scene').getBoundingClientRect().height;
    const trigger=key.startsWith('more-')?'more':key;
    const pop=context?'style':key.replace('more-','');
    if(context && trigger==='more')s.parentKey=key;
    if(['more','dim','style','width','color','custom','drop'].includes(pop)) {
      if(s.pop===pop&&!context)return closeMenu(f,s);
      s.anchor=['custom','drop'].includes(pop)?'color':trigger;
      s.pop=pop;
      redraw(f,s,'.popup .selected,.popup button:first-child,.track,.eyedrop');
      return;
    }
    if(!context && tools.slice(0,4).includes(pop)) {
      redraw(f,{...s,pop:null,tool:pop,anchor:pop},`[data-key="${pop}"]`);return;
    }
    if(key==='more-cam')return closeMenu(f,s);
    if(!/^[swf]\d$/.test(key))return;
    const n=Number(key[1]);
    if(key.startsWith('s'))s.color=n;
    if(key.startsWith('w'))s.width=sizes[n];
    if(key.startsWith('f'))s[n<2?'outline':'fill']=n;
    closeMenu(f,s);
  }
  root.addEventListener('contextmenu',e=>{
    const b=e.target.closest('.scene button');if(!b)return;
    const f=b.closest('.frame'),key=b.dataset.key;
    if(['rect','oval','more-rect','more-oval'].includes(key)){e.preventDefault();activate(f,key,true);}
    if(['dim','more-dim'].includes(key)) {
      e.preventDefault();const s=current.get(f)??all.find(v=>v.id===f.dataset.id);
      redraw(f,{...s,off:!s.off},`[data-key="${key}"]`);
    }
  });
  root.addEventListener('focusin',e=>{
    const f=e.target.closest('.frame');
    f?.querySelectorAll('.focus').forEach(el=>el.classList.remove('focus'));
    const menu=e.target.closest('.scene .popup');
    if(menu){
      const r=e.target.getBoundingClientRect(),m=menu.getBoundingClientRect();
      if(r.top<m.top+1)menu.scrollTop-=m.top+1-r.top;
      if(r.bottom>m.bottom-1)menu.scrollTop+=r.bottom-m.bottom+1;
    }
    f?.querySelector('.scene .tip')?.remove();
    if(e.target.matches('.tool:focus-visible') && !f.querySelector('.popup')) {
      const sc=f.querySelector('.scene'); sc.dataset.anchor=e.target.dataset.key;
      sc.insertAdjacentHTML('beforeend',tip(e.target.getAttribute('aria-label')));
      position(f,all.find(s=>s.id===f.dataset.id));
    }
  });
  function level(el,n) {
    n=Math.min(60,Math.max(0,Math.round(n)));
    el.setAttribute('aria-valuenow',n);el.style.setProperty('--p',n/60*100+'%');
    el.previousElementSibling.lastElementChild.textContent=n+'%';
    const f=el.closest('.frame');
    const s=current.get(f)??all.find(v=>v.id===f.dataset.id);
    current.set(f,{...s,level:n});
    el.closest('.scene').style.setProperty('--veil',s.off?0:n/100);
  }
  root.addEventListener('click',e=>{
    const sample=e.target.closest('.source-square');
    if(sample){
      const f=sample.closest('.frame'),s=current.get(f)??all.find(v=>v.id===f.dataset.id);
      // Щелчок по документу завершает выбор без клавиатурной подсказки. Esc возвращает фокус через closeMenu.
      if(s.pop==='drop')redraw(f,{...s,color:s.source,pop:null,tip:null,target:null});
      return;
    }
    if(e.target.closest('.eyedrop'))e.target.closest('.eyedrop').focus();
    const key=e.target.closest('.scene button');
    if(key)activate(key.closest('.frame'),key.dataset.key);
    const retry=e.target.closest('[data-key=retry]');
    if(retry){
      const f=retry.closest('.frame'),s=all.find(v=>v.id===f.dataset.id);
      f.querySelector('.capture').outerHTML=capture({...s,checked:s.requested,failure:null,target:'tick',effect:'focus'});
      f.querySelector('.tick').focus();return;
    }
    const tick=e.target.closest('.tick');
    if(tick?.parentElement.querySelector('.warning'))return;
    if(tick){tick.focus();tick.setAttribute('aria-checked',tick.getAttribute('aria-checked')!=='true');}
  });
  function pointer(e) {
    const track=e.target.closest('.track'); if(!track||!(e.buttons&1)) return;
    if(e.type==='pointerdown') track.setPointerCapture(e.pointerId);
    const r=track.querySelector('.rail').getBoundingClientRect();level(track,(e.clientX-r.left)*60/r.width);
  }
  root.addEventListener('pointerdown',pointer);root.addEventListener('pointermove',pointer);
  root.addEventListener('keydown',e=>{
    const el=e.target,pop=el.closest('.popup'),scene=el.closest('.scene');
    if(el.matches('.tick')&&[' ','Enter'].includes(e.key)){e.preventDefault();el.click();}
    if(el.matches('.track')&&['ArrowLeft','ArrowRight'].includes(e.key)) {
      e.preventDefault();level(el,+el.getAttribute('aria-valuenow')+(e.key==='ArrowRight'?1:-1));
    }
    if(pop && el.matches('button') && e.key.startsWith('Arrow')) {
      const buttons=[...pop.querySelectorAll('button')],dir=['ArrowUp','ArrowLeft'].includes(e.key)?-1:1;
      e.preventDefault();buttons[(buttons.indexOf(el)+dir+buttons.length)%buttons.length].focus();
    }
    if(scene && e.shiftKey && e.key==='F10' && ['rect','oval','more-rect','more-oval'].includes(el.dataset.key)) {
      e.preventDefault();activate(scene.closest('.frame'),el.dataset.key,true);
    }
    if(scene && e.key==='Escape') {
      const f=scene.closest('.frame'),s=current.get(f)??all.find(v=>v.id===f.dataset.id);
      if(s.pop)closeMenu(f,s);else scene.querySelector('.tip')?.remove();
    }
  });
}
