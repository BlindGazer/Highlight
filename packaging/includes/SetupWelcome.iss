{ The application page is the only interactive page before installation. }
function KnownPath(const ID:TGUID; Flags:Cardinal; Token:THandle;out Ptr:NativeUInt):Integer;external 'SHGetKnownFolderPath@shell32.dll stdcall';
function WideLength(Ptr:NativeUInt):Integer;external 'lstrlenW@kernel32.dll stdcall';
function CopyWide(Dest:String;Source:NativeUInt;Count:Integer):NativeUInt;external 'lstrcpynW@kernel32.dll stdcall';
procedure FreeWide(Ptr:NativeUInt);external 'CoTaskMemFree@ole32.dll stdcall';
var
 WelcomeDraft:String;
 WelcomeDraftChanged,WelcomeIsMigration:Boolean;
 WelcomePage:TWizardPage;
 WelcomeEdits:array[0..1] of TNewEdit;
 WelcomeButtons:array[0..1] of TNewButton;
function TakeWide(P:NativeUInt):String;
var N:Integer;
begin try N:=WideLength(P);SetLength(Result,N+1);CopyWide(Result,P,N+1);SetLength(Result,N);finally FreeWide(P);end;end;
procedure CheckHR(H:Integer);begin if H<0 then RaiseException(Format('Ошибка выбора папки: %.8x',[H]));end;
function Known(Id:String):String;var P:NativeUInt;begin CheckHR(KnownPath(StringToGuid(Id),$4000,0,P));Result:=TakeWide(P);end;
function WelcomePick(var Value:String;Title:String;Index:Integer):Boolean;
var Base,Parent:String;
begin
 { Inno 7.1.1 BrowseForFolder uses IFileDialog with FOS_PICKFOLDERS. }
 Base:=Value;
 { Do not probe an inaccessible network share just to open the picker. }
 if (Length(Base)<3) or (Copy(Base,2,2)<>':\') then begin
   if Root<>'' then Base:=Root else Base:=ExpandConstant('{sd}\');
   Title:=Title+' — выберите папку на локальном диске';
 end;
 while (Length(Base)>3) and not DirExists(Base) do begin Parent:=ExtractFileDir(Base);if (Parent='') or (Length(Parent)>=Length(Base)) then RaiseException('Исходная папка недоступна.');Base:=Parent;end;
 StartEvidence(Index);try Result:=BrowseForFolder(Title,Base,True);finally StopEvidence();end;
 if Result then Value:=Base;
end;
procedure RevealPath(Edit:TNewEdit);
begin
 Edit.Hint:=Edit.Text;Edit.SelStart:=Length(Edit.Text);Edit.SelLength:=0;
 SendMessage(Edit.Handle,$00B7,0,0); { EM_SCROLLCARET; preserve full accessible text. }
end;
procedure WelcomeClick(Sender:TObject);
var I:Integer;V,Title:String;
begin
 if Sender=WelcomeButtons[0] then begin I:=0;V:=WizardForm.DirEdit.Text;Title:='Папка программы';end else begin I:=1;V:=WelcomeDraft;Title:='Папка черновиков';end;
 try if WelcomePick(V,Title,I) then begin if I=0 then WizardForm.DirEdit.Text:=V else begin WelcomeDraft:=V;WelcomeDraftChanged:=True;end;WelcomeEdits[I].Text:=V;RevealPath(WelcomeEdits[I]);end;
 except MsgBox(GetExceptionMessage(),mbError,MB_OK);end;
end;
function WelcomeWrite(H:THandle;var B:Byte;Length:Cardinal;var Written:Cardinal;Overlapped:NativeUInt):Integer;external 'WriteFile@kernel32.dll stdcall';
procedure WelcomeSaveFresh();
var H:THandle;B:array of Byte;I,V:Integer;Written:Cardinal;P:String;Yes:Byte;
begin
 P:=ExpandConstant('{app}\settings');if not ValidDir(P) then RaiseException('Некорректная папка настроек.');
 H:=OpenFileNative(P+'\draft-folder.bin',$40010000,0,0,1,$00200080,0);if H=THandle(-1) then RaiseException('Не удалось создать настройку папки черновиков.');
 try try SetArrayLength(B,Length(WelcomeDraft)*2);for I:=1 to Length(WelcomeDraft) do begin V:=Ord(WelcomeDraft[I]);B[2*I-2]:=V and 255;B[2*I-1]:=V shr 8;end;
 if Length(WelcomeDraft)>0 then if (WelcomeWrite(H,B[0],GetArrayLength(B),Written,0)=0) or (Written<>Cardinal(GetArrayLength(B))) then RaiseException('Не удалось записать настройку папки черновиков.');
 except Yes:=1;if DisposeNative(H,4,Yes,1)=0 then RaiseException('Не удалось удалить незавершённый файл настроек.');RaiseException(GetExceptionMessage());end;
 finally CloseNative(H);end;
end;
procedure BuildWelcome();
var I,Y:Integer;L:TNewStaticText;S:String;
begin
 WelcomePage:=CreateCustomPage(wpWelcome,'Highlight','Разметка экрана и снимки с помощью «Ножниц» Windows.');
 WizardForm.Caption:='Highlight';
 for I:=0 to 1 do begin Y:=ScaleY(12+I*70);if I=0 then S:='Папка программы' else S:='Папка черновиков';
 L:=TNewStaticText.Create(WelcomePage);L.Parent:=WelcomePage.Surface;L.SetBounds(0,Y,WelcomePage.SurfaceWidth,ScaleY(18));L.Caption:=S;
 WelcomeButtons[I]:=TNewButton.Create(WelcomePage);with WelcomeButtons[I] do begin Parent:=WelcomePage.Surface;Caption:='Изменить…';SetBounds(WelcomePage.SurfaceWidth-ScaleX(92),Y+ScaleY(20),ScaleX(92),ScaleY(25));Anchors:=[akTop,akRight];OnClick:=@WelcomeClick;end;
 WelcomeEdits[I]:=TNewEdit.Create(WelcomePage);with WelcomeEdits[I] do begin Parent:=WelcomePage.Surface;ReadOnly:=True;SetBounds(0,Y+ScaleY(21),WelcomePage.SurfaceWidth-ScaleX(100),ScaleY(23));Anchors:=[akLeft,akTop,akRight];ShowHint:=True;end;
 end;
 WelcomeEdits[0].Text:=WizardForm.DirEdit.Text;WelcomeEdits[1].Text:=WelcomeDraft;if WelcomeDraft='' then WelcomeEdits[1].Text:='Отключено';
 for I:=0 to 1 do WelcomeEdits[I].Hint:=WelcomeEdits[I].Text;
end;
function UnderRoot(P:String):Boolean;begin Result:=(Root='') or (CompareText(Copy(P,1,Length(Root)+1),Root+'\')=0);end;
procedure InitializeWizard();
var A,D,Old,Arg:String;
begin
 if Root='' then begin A:=Known('{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}')+'\Programs\Highlight';D:=Known('{33E28130-4E1E-4676-835A-98395C3BC3BB}');end else begin
 A:=Root+'\LocalAppData\Programs\Highlight';D:=GetEnv('HIGHLIGHT_SETUP_TEST_PICTURES');if D='' then D:=Root+'\Pictures';if not UnderRoot(D) or not ValidDir(D) then RaiseException('Недопустимый тестовый путь Pictures.');end;
 D:=AddBackslash(D)+'Highlight';Old:=LegacyLocation();WelcomeIsMigration:=Old<>'';if Old<>'' then begin A:=Old;D:=LegacyDraft(Old);end;
 Arg:=ExpandConstant('{param:DIR|}');if Arg<>'' then A:=Arg;Arg:=ExpandConstant('{param:DRAFTDIR|}');if Arg<>'' then begin D:=Arg;WelcomeDraftChanged:=True;end;
 WizardForm.DirEdit.Text:=A;WelcomeDraft:=D;BuildWelcome();
end;
procedure CurPageChanged(CurPageID:Integer);
var Spare:Integer;
begin if CurPageID=WelcomePage.ID then begin
 WizardForm.NextButton.Caption:='Установить';
 Spare:=WelcomePage.SurfaceHeight-(WelcomeButtons[1].Top+WelcomeButtons[1].Height+ScaleY(18));
 if Spare>0 then WizardForm.ClientHeight:=WizardForm.ClientHeight-Spare;
 RevealPath(WelcomeEdits[0]);RevealPath(WelcomeEdits[1]);
 end;end;
