; Build with ISCC 7.1.1 x64. The sandbox redirects locations, not the workflow.
[Setup]
AppId=Highlight
AppName=Highlight
AppVersion={#AppVersion}
AppPublisher=Highlight contributors
DefaultDirName={localappdata}\Programs\Highlight
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CreateUninstallRegKey=no
UsePreviousAppDir=no
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableWelcomePage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
WizardStyle=modern dynamic
SetupIconFile=assets\Highlight.ico
WizardSmallImageFile=assets\Highlight.png
WizardSmallImageFileDynamicDark=assets\Highlight.png
OutputDir={#OutputDir}
OutputBaseFilename=HighlightSetup
Compression=lzma2
SolidCompression=yes
UninstallDisplayIcon={app}\highlight.exe
CloseApplications=no
RestartApplications=no
[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
[Files]
Source: "{#AppPayload}"; DestName: "highlight.exe"; DestDir: "{tmp}\HighlightStage"; Flags: ignoreversion deleteafterinstall
Source: "{#LicenseFile}"; DestName: "LICENSE.md"; DestDir: "{tmp}\HighlightStage"; Flags: ignoreversion deleteafterinstall
[Icons]
Name: "{tmp}\HighlightStage\Highlight"; Filename: "{app}\highlight.exe"; WorkingDir: "{app}"; Flags: uninsneveruninstall
[Registry]
; Expansion failures here are fatal before the registry retry/ignore loop.
Root: HKCU; Subkey: "{code:InstallOwnedRegistration}"; ValueType: none
[Code]
const
  Prefix = 'Highlight-Setup-Test-';
  LiveKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Highlight';
  Reparse = $400;
type
  TFileInfo = record
    Attr, CLo, CHi, ALo, AHi, WLo, WHi, Volume, SizeHi, SizeLo, Links, IndexHi, IndexLo: Cardinal;
  end;
function OpenFileNative(Path: String; Access, Share: Cardinal; Security: NativeUInt; Disposition, Flags: Cardinal; Template: THandle): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function InfoNative(H: THandle; var Info: TFileInfo): Integer;
  external 'GetFileInformationByHandle@kernel32.dll stdcall';
function DisposeNative(H: THandle; InfoClass: Integer; var Delete: Byte; Size: Cardinal): Integer;
  external 'SetFileInformationByHandle@kernel32.dll stdcall';
function CloseNative(H:THandle):Integer; external 'CloseHandle@kernel32.dll stdcall';
function AttrNative(Path:String):Cardinal; external 'GetFileAttributesW@kernel32.dll stdcall';
function GetTempPathNative(Size:Cardinal; Path:String):Cardinal; external 'GetTempPathW@kernel32.dll stdcall';
var
  Root, Key: String;
  Handles: array[0..2] of THandle;
  Pins: array of THandle;
  Checked: Boolean;
function Eq(A,B:String):Boolean; begin Result:=CompareText(A,B)=0; end;
function ValidDir(P:String):Boolean;
var A:Cardinal; Parent:String;
begin
  Result:=False;
  if (Length(P)<3) or (P[2]<>':') or (P[3]<>'\') or not Eq(ExpandFileName(P),P) then exit;
  while Length(P)>3 do begin
    if (Pos(':',Copy(P,3,Length(P)))<>0) or (P[Length(P)]='.') or (P[Length(P)]=' ') then exit;
    A:=AttrNative(P);
    if (A<>$FFFFFFFF) and (((A and Reparse)<>0) or ((A and $10)=0)) then exit;
    Parent:=ExtractFileDir(P); if Parent=P then exit; P:=Parent;
  end;
  Result:=True;
end;
function Configure():Boolean;
var Id,T:String; I,N:Integer;
begin
 Root:=GetEnv('HIGHLIGHT_SETUP_TEST_ROOT'); Key:=LiveKey; Result:=Root=''; if Result then exit;
 SetLength(T,32768); N:=GetTempPathNative(32768,T); if (N<1) or (N>=32768) then exit; SetLength(T,N);
 if not ValidDir(Root) or not DirExists(Root) or not Eq(RemoveBackslashUnlessRoot(T),ExtractFileDir(Root)) then exit;
 Id:=ExtractFileName(Root); if Copy(Id,1,Length(Prefix))<>Prefix then exit; Delete(Id,1,Length(Prefix));
 if Length(Id)<>32 then exit;
 for I:=1 to Length(Id) do if Pos(Lowercase(Id[I]),'0123456789abcdef')=0 then exit;
 Key:='Software\Highlight.Setup.Tests\'+Lowercase(Id); Result:=True;
end;
function GetPrograms(Param:String):String; begin if Root='' then Result:=ExpandConstant('{userprograms}') else Result:=Root+'\Programs'; end;
function Owned(I:Integer):String;
begin case I of 0: Result:=ExpandConstant('{app}\highlight.exe'); 1: Result:=ExpandConstant('{app}\LICENSE.md'); else Result:=GetPrograms('')+'\Highlight.lnk'; end; end;
function InitializeSetup():Boolean; begin Result:=Configure() and not IsAdmin; end;
function LegacyLocation():String; forward;
function LegacyDraft(App:String):String; forward;
function LegacyPrepare(App:String):String; forward;
function RegCreateHeld(Root:NativeInt;Name:String;Reserved:Cardinal;Cls:NativeUInt;Options,Access:Cardinal;Security:NativeUInt;var Handle:NativeUInt;var Disposition:Cardinal):Integer; external 'RegCreateKeyExW@advapi32.dll stdcall';
function RegOpenHeld(Root:NativeInt;Name:String;Options,Access:Cardinal;var Handle:NativeUInt):Integer; external 'RegOpenKeyExW@advapi32.dll stdcall';
function RegCloseHeld(H:NativeUInt):Integer; external 'RegCloseKey@advapi32.dll stdcall';
function RegTextHeld(H:NativeUInt;Name:String;Reserved,Kind:Cardinal;Value:String;Bytes:Cardinal):Integer; external 'RegSetValueExW@advapi32.dll stdcall';
function RegNumberHeld(H:NativeUInt;Name:String;Reserved,Kind:Cardinal;var Value:Cardinal;Bytes:Cardinal):Integer; external 'RegSetValueExW@advapi32.dll stdcall';
function RegDropHeld(H:NativeUInt;Name:String):Integer; external 'RegDeleteValueW@advapi32.dll stdcall';
var RegHeld:NativeUInt;FreshReserved:Boolean;
var FreshNames:array of String;
procedure TrackValue(Name:String);var N:Integer;begin if FreshReserved then begin N:=GetArrayLength(FreshNames);SetArrayLength(FreshNames,N+1);FreshNames[N]:=Name;end;end;
function PutText(Name,Value:String):Boolean;begin Result:=RegTextHeld(RegHeld,Name,0,1,Value,(Length(Value)+1)*2)=0;if Result then TrackValue(Name);end;
function PutNumber(Name:String;Value:Cardinal):Boolean;begin Result:=RegNumberHeld(RegHeld,Name,0,4,Value,4)=0;if Result then TrackValue(Name);end;
function DropValue(Name:String):Boolean;var R:Integer;begin R:=RegDropHeld(RegHeld,Name);Result:=(R=0) or (R=2);end;
function ReserveReg(Old:Boolean):Boolean;
var Disp:Cardinal;R:Integer;
begin Result:=False;if RegHeld<>0 then exit;
 if Old then R:=RegOpenHeld(-2147483647,Key,0,$103,RegHeld) else begin
 R:=RegCreateHeld(-2147483647,Key,0,0,0,$1010B,0,RegHeld,Disp);
 if (R=0) and (Disp<>1) then begin RegCloseHeld(RegHeld);RegHeld:=0;exit;end;FreshReserved:=R=0;end;Result:=R=0;end;
function RegInfoHeld(H:NativeUInt;Cls,Count,Reserved:NativeUInt;var Subkeys:Cardinal;MaxName,MaxCls:NativeUInt;var Values:Cardinal;MaxValueName,MaxBytes,Security,Time:NativeUInt):Integer;external 'RegQueryInfoKeyW@advapi32.dll stdcall';
function DeleteExactKey(H:NativeUInt):Integer;external 'NtDeleteKey@ntdll.dll stdcall';
procedure ReleaseReservation();var Subkeys,Values:Cardinal;I:Integer;
begin if RegHeld=0 then exit;if FreshReserved then for I:=0 to GetArrayLength(FreshNames)-1 do DropValue(FreshNames[I]);SetArrayLength(FreshNames,0);
 if FreshReserved then if RegInfoHeld(RegHeld,0,0,0,Subkeys,0,0,Values,0,0,0,0)=0 then if (Subkeys=0) and (Values=0) then if DeleteExactKey(RegHeld)<>0 then Log('Не удалось убрать пустую регистрацию.');
 RegCloseHeld(RegHeld);RegHeld:=0;FreshReserved:=False;end;
procedure LegacyWriteDraft(Value:String); forward;
procedure LegacyCommit(); forward;
procedure LegacyRollback(); forward;
#include "includes/PickerEvidence.iss"
#include "includes/SetupWelcome.iss"
{ 64-bit NT ABI; the recipe is compiled exclusively for AMD64. }
type TDirName=record Len,MaxLen:Word;Padding:Cardinal;Buffer:NativeUInt;end;
 TDirAttrs=record Size,Pad:Cardinal;Parent:THandle;Name:NativeUInt;Flags,Pad2:Cardinal;SD,SQOS:NativeUInt;end;
 TDirIO=record Status,Information:NativeUInt;end;
function AllocNative(Flags:Cardinal;Bytes:NativeUInt):NativeUInt;external 'LocalAlloc@kernel32.dll stdcall';
function FreeNative(P:NativeUInt):NativeUInt;external 'LocalFree@kernel32.dll stdcall';
function MakeDirName(P:NativeUInt;Text:String):Byte;external 'RtlCreateUnicodeString@ntdll.dll stdcall';
procedure ReleaseDirName(P:NativeUInt);external 'RtlFreeUnicodeString@ntdll.dll stdcall';
function NewDirNative(var H:THandle;Access:Cardinal;var A:TDirAttrs;var IO:TDirIO;AllocSize:NativeUInt;Attr,Share,Disposition,Options:Cardinal;EA:NativeUInt;EALength:Cardinal):Integer;external 'NtCreateFile@ntdll.dll stdcall';
var DraftCreated:array of THandle;DraftCreatedPaths:array of String;
    CompletionFailed:Boolean;
procedure FinishDraftDirs(Commit:Boolean);
var I:Integer; Yes:Byte;
begin Yes:=1;for I:=GetArrayLength(DraftCreated)-1 downto 0 do begin
 if not Commit then if DisposeNative(DraftCreated[I],4,Yes,1)=0 then Log('Непустая или занятая папка оставлена.');
 CloseNative(DraftCreated[I]);end;SetArrayLength(DraftCreated,0);SetArrayLength(DraftCreatedPaths,0);end;
function EnsureDraftDir(P:String):Boolean;
var H,PH:THandle;F:TFileInfo;N,J:Integer;Parent,Leaf:String;A:TDirAttrs;IO:TDirIO;Borrowed:Boolean;
begin Result:=False;if not ValidDir(P) then exit;
 if DirExists(P) then begin Result:=True;exit;end;
 if Length(P)<=3 then exit;Parent:=ExtractFileDir(P);
 if (Parent='') or (Length(Parent)>=Length(P)) then exit;
 if not EnsureDraftDir(Parent) then exit;
 Leaf:=ExtractFileName(P);if (Leaf='') or (Leaf='.') or (Leaf='..') or (Pos('\',Leaf)<>0) then exit;
 Borrowed:=False;PH:=0;for J:=0 to GetArrayLength(DraftCreated)-1 do if Eq(DraftCreatedPaths[J],Parent) then begin PH:=DraftCreated[J];Borrowed:=True;break;end;
 if not Borrowed then PH:=OpenFileNative(Parent,$80,3,0,3,$02200000,0);if PH=THandle(-1) then exit;
 try if (InfoNative(PH,F)=0) or ((F.Attr and $410)<>$10) then exit;
 A.Size:=48;A.Parent:=PH;A.Flags:=$40;A.Name:=AllocNative($40,16);if A.Name=0 then exit;
 try if MakeDirName(A.Name,Leaf)=0 then exit;
 try N:=GetArrayLength(DraftCreated);SetArrayLength(DraftCreated,N+1);SetArrayLength(DraftCreatedPaths,N+1);DraftCreatedPaths[N]:=P;
 { FILE_CREATE only: failure never adopts an existing directory. No second open. }
 if NewDirNative(H,$10080,A,IO,0,$10,3,2,$00200001,0,0)<0 then begin SetArrayLength(DraftCreated,N);SetArrayLength(DraftCreatedPaths,N);exit;end;
 DraftCreated[N]:=H;Result:=True;
 finally ReleaseDirName(A.Name);end;
 finally FreeNative(A.Name);end;
 finally if not Borrowed then CloseNative(PH);end;
end;
function PrepareToInstall(var NeedsRestart:Boolean):String;
var App:String; R:TFindRec;
begin
 App:=ExpandConstant('{app}'); Result:='Выберите новую пустую папку установки.';
 if (Length(App)<=3) or not ValidDir(App) or not ValidDir(GetPrograms('')) or not UnderRoot(App) or Eq(App,GetPrograms('')) then exit;
 if (WelcomeDraft<>'') and ((LegacyLocation()='') or WelcomeDraftChanged) then begin
 Result:='Нажмите «Изменить…» и выберите папку черновиков на локальном диске.';if not ValidDir(WelcomeDraft) or not UnderRoot(WelcomeDraft) then exit;
 end;
 Result:='В папке программ уже существует одноимённая ссылка.';
 if (AttrNative(ChangeFileExt(Owned(2),''))<>$FFFFFFFF) or (AttrNative(ChangeFileExt(Owned(2),'.url'))<>$FFFFFFFF) or (AttrNative(ChangeFileExt(Owned(2),'.pif'))<>$FFFFFFFF) then exit;
 if WelcomeIsMigration then begin Result:='Регистрация недоступна.';if not ReserveReg(True) then exit;Result:=LegacyPrepare(App);if Result<>'' then begin ReleaseReservation();exit;end;end else begin
 Result:='Выберите новую пустую папку установки.';
 if FindFirst(App+'\*',R) then try repeat if (R.Name<>'.') and (R.Name<>'..') then exit; until not FindNext(R); finally FindClose(R); end;
 Result:='Регистрация или ярлык уже существует.'; if (AttrNative(Owned(2))<>$FFFFFFFF) or not ReserveReg(False) then exit;end;
 if (WelcomeDraft<>'') and ((not WelcomeIsMigration) or WelcomeDraftChanged) then if not EnsureDraftDir(WelcomeDraft) then begin FinishDraftDirs(False);LegacyRollback();ReleaseReservation();Result:='Не удалось создать папку черновиков.';exit;end;
 if not EnsureDraftDir(App+'\settings') or not EnsureDraftDir(GetPrograms('')) then begin FinishDraftDirs(False);LegacyRollback();ReleaseReservation();Result:='Не удалось создать папку настроек или ярлыка.';exit;end;
 if WelcomeIsMigration and WelcomeDraftChanged then begin
   try LegacyWriteDraft(WelcomeDraft);
   except Result:=GetExceptionMessage();try LegacyRollback();finally FinishDraftDirs(False);ReleaseReservation();end;exit;end;
 end;
 Result:='';
end;
function PinDir(P:String):Boolean;
var H:THandle; F:TFileInfo; N:Integer;
begin
 Result:=False; if not ValidDir(P) then exit;
 for N:=0 to GetArrayLength(DraftCreatedPaths)-1 do if Eq(DraftCreatedPaths[N],P) then begin Result:=True;exit;end;
 if Length(P)>3 then if not PinDir(ExtractFileDir(P)) then exit;
 H:=OpenFileNative(P,$80,3,0,3,$02200000,0);if H=THandle(-1) then exit;
 if (InfoNative(H,F)=0) or ((F.Attr and $410)<>$10) then begin CloseNative(H);exit;end;
 N:=GetArrayLength(Pins);SetArrayLength(Pins,N+1);Pins[N]:=H;Result:=True;
end;
procedure ReleaseHandles();var I:Integer;begin
 for I:=0 to 2 do if Handles[I]<>0 then begin CloseNative(Handles[I]);Handles[I]:=0;end;
 for I:=0 to GetArrayLength(Pins)-1 do CloseNative(Pins[I]);SetArrayLength(Pins,0);
end;
function ReadNative(H:THandle;var Buffer:Byte;Count:Cardinal;var Got:Cardinal;Overlapped:NativeUInt):Integer;external 'ReadFile@kernel32.dll stdcall';
function CryptAcquire(var Provider:NativeUInt;Container,ProviderName:NativeUInt;ProviderType,Flags:Cardinal):Integer;external 'CryptAcquireContextW@advapi32.dll stdcall';
function CryptCreate(Provider:NativeUInt;Alg:Cardinal;KeyHandle:NativeUInt;Flags:Cardinal;var Hash:NativeUInt):Integer;external 'CryptCreateHash@advapi32.dll stdcall';
function CryptData(Hash:NativeUInt;var Buffer:Byte;Count,Flags:Cardinal):Integer;external 'CryptHashData@advapi32.dll stdcall';
function CryptParam(Hash:NativeUInt;Param:Cardinal;var Buffer:Byte;var Count:Cardinal;Flags:Cardinal):Integer;external 'CryptGetHashParam@advapi32.dll stdcall';
function CryptDestroy(Hash:NativeUInt):Integer;external 'CryptDestroyHash@advapi32.dll stdcall';
function CryptRelease(Provider:NativeUInt;Flags:Cardinal):Integer;external 'CryptReleaseContext@advapi32.dll stdcall';
function HashHandle(H:THandle):String;
var Provider,Hash:NativeUInt; B:array of Byte; Got:Cardinal; I:Integer;
begin
 Result:='';SetArrayLength(B,65536);if CryptAcquire(Provider,0,0,24,$F0000000)=0 then exit;
 try if CryptCreate(Provider,$800C,0,0,Hash)=0 then exit;
 try repeat if ReadNative(H,B[0],65536,Got,0)=0 then exit;if Got<>0 then if CryptData(Hash,B[0],Got,0)=0 then exit;until Got=0;
 Got:=32;if CryptParam(Hash,2,B[0],Got,0)=0 then exit;if Got<>32 then exit;
 for I:=0 to 31 do Result:=Result+Format('%.2x',[Integer(B[I])]);
 finally CryptDestroy(Hash);end;
 finally CryptRelease(Provider,0);end;
end;
function Identity(I:Integer; ForDelete:Boolean):String;
var H:THandle; F:TFileInfo; A,Share:Cardinal;
begin
 Result:='';A:=$80000000;Share:=1;
 if ForDelete then begin A:=A or $10000;Share:=0;end;
 H:=OpenFileNative(Owned(I),A,Share,0,3,$00200000,0);if H=THandle(-1) then exit;
 Handles[I]:=H;if (InfoNative(H,F)=0) or ((F.Attr and $410)<>0) then exit;
 Result:=HashHandle(H);if Length(Result)<>64 then begin Result:='';exit;end;
 Result:=Format('%x:%x:%x:%x:%x:',[F.Volume,F.IndexHi,F.IndexLo,F.CHi,F.CLo])+Result;
end;
#include "includes/LegacyMigration.iss"
var DeliveredHandles:array[0..2] of THandle; Receipts:array[0..2] of String;
procedure FinishDeliveredHandles(Commit:Boolean);
var I:Integer;Yes:Byte;
begin Yes:=1;for I:=2 downto 0 do if DeliveredHandles[I]<>0 then begin
 if not Commit then if DisposeNative(DeliveredHandles[I],4,Yes,1)=0 then Log('Не удалось удалить созданный файл по дескриптору.');CloseNative(DeliveredHandles[I]);DeliveredHandles[I]:=0;end;end;
procedure PublishOne(I:Integer);
var Src,Dst:THandle;P,Expected,Actual:String;F:TFileInfo;B:array of Byte;Got,Written:Cardinal;
begin P:=ExpandConstant('{tmp}\HighlightStage\')+ExtractFileName(Owned(I));
 Src:=OpenFileNative(P,$80000000,1,0,3,$00200000,0);if Src=THandle(-1) then RaiseException('Нет подготовленного файла.');
 try if not PinDir(ExtractFileDir(Owned(I))) then RaiseException('Недопустимая целевая папка.');
 Expected:=HashHandle(Src);if (Length(Expected)<>64) or (LegacySeek(Src,0,0,0)<>0) then RaiseException('Ошибка чтения подготовленного файла.');
 Dst:=OpenFileNative(Owned(I),$C0010000,1,0,1,$00200080,0);if Dst=THandle(-1) then RaiseException('Нельзя создать файл: '+Owned(I));DeliveredHandles[I]:=Dst;
 SetArrayLength(B,65536);repeat if ReadNative(Src,B[0],65536,Got,0)=0 then RaiseException('Ошибка чтения.');if Got<>0 then if (WelcomeWrite(Dst,B[0],Got,Written,0)=0) or (Written<>Got) then RaiseException('Ошибка записи.');until Got=0;
 if LegacySeek(Dst,0,0,0)<>0 then RaiseException('Ошибка проверки записи.');Actual:=HashHandle(Dst);
 if (Actual<>Expected) or (InfoNative(Dst,F)=0) then RaiseException('Ошибка проверки записи.');Receipts[I]:=Format('%x:%x:%x:%x:%x:',[F.Volume,F.IndexHi,F.IndexLo,F.CHi,F.CLo])+Actual;
 finally CloseNative(Src);end;end;
procedure RegisterPackage();
var I:Integer; S:String;
begin
 if RegHeld=0 then RaiseException('Регистрация недоступна.');
 if WelcomeIsMigration then LegacyTouched:=True;
 try try
 for I:=0 to 2 do begin S:=Receipts[I];if S='' then RaiseException('Не удалось проверить файл: '+Owned(I));if not PutText('Owned'+IntToStr(I),S) then RaiseException('Ошибка записи регистрации.');end;
 if not (PutText('DisplayName','Highlight') and PutText('DisplayVersion','{#AppVersion}') and PutText('Publisher','Highlight contributors') and PutText('DisplayIcon',Owned(0)) and PutText('InstallLocation',ExpandConstant('{app}')) and PutText('UninstallString','"'+ExpandConstant('{uninstallexe}')+'"')) then RaiseException('Ошибка регистрации Highlight.');
 except RaiseException(GetExceptionMessage());end;
 finally ReleaseHandles();end;
end;
procedure MeasureInstalledSize(FinalSize:Boolean);
var I:Integer;P:String;Size,Total:Int64;F:TFileInfo;
begin Total:=0;for I:=0 to 3 do begin case I of 0:P:=Owned(0);1:P:=Owned(1);2:P:=ExpandConstant('{uninstallexe}');else P:=ChangeFileExt(ExpandConstant('{uninstallexe}'),'.dat');end;
 if I<2 then begin if InfoNative(DeliveredHandles[I],F)=0 then RaiseException('Не удалось определить размер установки.');Size:=Int64(F.SizeHi)*4294967296+F.SizeLo;end else if not FileSize64(P,Size) then begin if FinalSize then RaiseException('Не удалось определить размер установки.');Size:=0;end;Total:=Total+Size;end;
 if not PutNumber('EstimatedSize',(Total+1023) div 1024) then RaiseException('Ошибка записи размера установки.');end;
function InstallOwnedRegistration(Param:String):String;
var I:Integer;
begin Log('Committing verified registration');try for I:=0 to 2 do PublishOne(I);RegisterPackage();MeasureInstalledSize(False);if not WelcomeIsMigration then WelcomeSaveFresh();Result:=Key;
 except FinishDeliveredHandles(False);RaiseException(GetExceptionMessage());end;end;
procedure CurStepChanged(Step:TSetupStep);
var Failure:String;
begin if Step=ssPostInstall then begin
 CompletionFailed:=True;
 try try MeasureInstalledSize(True);except Log('Сохранена предварительная оценка размера: '+GetExceptionMessage());end;LegacyCommit();FinishDeliveredHandles(True);FreshReserved:=False;ReleaseReservation();FinishDraftDirs(True);CompletionFailed:=False;
 except Failure:='Установка Highlight не завершена: '+GetExceptionMessage();Log(Failure);SuppressibleMsgBox(Failure,mbError,MB_OK,IDOK);end;
 end;end;
function GetCustomSetupExitCode():Integer;begin if CompletionFailed then Result:=20 else Result:=0;end;
procedure DeinitializeSetup();begin FinishDeliveredHandles(False);ReleaseHandles();try LegacyRollback();finally ReleaseReservation();FinishDraftDirs(False);end;end;
#include "includes/RunningHighlight.iss"
#include "includes/RemovalRegistration.iss"

var InstalledImage: TRunningFileId;
procedure VerifyRemovalFiles(ForDelete: Boolean);
var I: Integer; Actual, Registered, Location: String;
begin
  if not RegQueryStringValue(HKCU, Key, 'InstallLocation', Location) or
     not Eq(Location, ExpandConstant('{app}')) then RaiseException('Изменился путь установки Highlight.');
  for I := 0 to 2 do begin
    if Handles[I] <> 0 then begin
      CloseNative(Handles[I]);
      Handles[I] := 0;
    end;
    Actual := Identity(I, ForDelete);
    if (Actual = '') or not RegQueryStringValue(HKCU, Key, 'Owned' + IntToStr(I), Registered) or
       not Eq(Registered, Actual) or (ForDelete and not Eq(Receipts[I], Actual)) then
      RaiseException('Файл занят, изменён или заменён: ' + Owned(I) + '. Проверьте файл и закройте использующую его программу.');
    if not ForDelete then Receipts[I] := Actual;
  end;
  if not ForDelete then InstalledImage := RunningId(Handles[0])
  else if not SameRunningFile(InstalledImage, RunningId(Handles[0])) then RunningUnknown();
end;

function InitializeUninstall():Boolean;
begin
  Result := False;
  try
    if not Configure() or IsAdmin then RaiseException('Запустите удаление без прав администратора.');
    if not UnderRoot(ExpandConstant('{app}')) or not PinDir(ExpandConstant('{app}')) or
       not PinDir(GetPrograms('')) then RaiseException('Проверьте папки установки Highlight и меню «Пуск».');
    VerifyRemovalFiles(False);
    Result := True;
  except
    ReleaseHandles();
    MsgBox(GetExceptionMessage() + ' Повторите удаление.', mbError, MB_OK);
  end;
end;

var UninstallerGuard: THandle;

procedure ReleaseUninstaller();
begin
  if UninstallerGuard <> 0 then CloseNative(UninstallerGuard);
  UninstallerGuard := 0;
end;

procedure GuardUninstaller();
var H: THandle; F: TFileInfo;
begin
  { Inno's first phase still runs from this file. Reserve DELETE without
    marking it for deletion. Only Inno itself deletes it after that phase exits. }
  H := OpenFileNative(ExpandConstant('{uninstallexe}'), $10080, 4, 0, 3, $00200000, 0);
  if H = THandle(-1) then
    RaiseException('Деинсталлятор Highlight занят или недоступен. Закройте программу, которая удерживает файл.');
  UninstallerGuard := H;
  if (InfoNative(H, F) = 0) or ((F.Attr and $411) <> 0) then
    RaiseException('Проверьте доступ к файлу деинсталлятора Highlight.');
end;

procedure PrepareConfirmedRemoval();
begin
  GuardUninstaller();
  try
    ScanRunning(False);
    RequestRunning(0);
    RequestRunning(1);
    WaitRunning();
  finally
    ReleaseRunning();
  end;
  VerifyRemovalFiles(True);
  Checked := True;
end;

procedure DeleteVerifiedFiles();
var I, Marked: Integer; Yes, No: Byte; Tx: THandle; Failure: String;
begin
  if not Checked then RaiseException('Нет подтверждённого состава установки.');
  ScanRunning(True);
  Yes := 1;
  No := 0;
  Marked := 0;
  Tx := StartRemovalTx(0, 0, 0, 0, 0, 0, 0);
  if Tx = THandle(-1) then RegistrationFailure();
  try
    StageRegistrationRemoval(Tx);
    { Keep dispositions reversible until the registry commit succeeds. }
    try
      for I := 0 to 2 do begin
        if DisposeNative(Handles[I], 4, Yes, 1) = 0 then
          RaiseException('Не удалось удалить ' + Owned(I) + '. Проверьте, не занят ли файл.');
        Marked := Marked + 1;
      end;
      if CommitRemovalTx(Tx) = 0 then RegistrationFailure();
    except
      Failure := GetExceptionMessage();
      for I := 0 to Marked - 1 do
        if DisposeNative(Handles[I], 4, No, 1) = 0 then
          Failure := Failure + ' Не удалось отменить удаление: ' + Owned(I) + '.';
      RaiseException(Failure);
    end;
  finally
    { Closing the last uncommitted KTM handle rolls the registration back. }
    CloseNative(Tx);
  end;
  ReleaseHandles();
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var Failure: String;
begin
  try
    if Step = usAppMutexCheck then PrepareConfirmedRemoval();
    if Step = usUninstall then DeleteVerifiedFiles();
    if Step = usPostUninstall then ReleaseUninstaller();
  except
    Failure := GetExceptionMessage();
    ReleaseUninstaller();
    ReleaseHandles();
    MsgBox(Failure + ' Повторите удаление.', mbError, MB_OK);
    Abort();
  end;
end;
procedure DeinitializeUninstall();
begin
  ReleaseUninstaller();
  ReleaseHandles();
end;
