{ x64 only. Keep the process handles until the last wait, never terminate by name.
  Pascal Script records are packed: PROCESSENTRY32W has padding before the heap
  pointer and after szExeFile (offset 44; total size 568). }
type
  TRunningFileId = record
    Volume, LowPart, HighPart: Int64;
  end;
  TRunningEntry = record
    Bytes, Usage, Pid, Padding: Cardinal;
    Heap: NativeUInt;
    ModuleId, Threads, ParentPid, Priority, Flags: Cardinal;
    Image: array[0..259] of Char;
    Tail: Cardinal;
  end;
  TRunningTarget = record
    ProcessHandle: THandle;
    Pid, Tid: Cardinal;
    Host: HWND;
  end;
var
  RunningTargets: array of TRunningTarget;
  RunningSession, SearchingPid, FoundThread: Cardinal;
  FoundHost: HWND;
  MultipleHosts: Boolean;

function RunningSnapshot(Flags, Pid: Cardinal): THandle; external 'CreateToolhelp32Snapshot@kernel32.dll stdcall';
function RunningFirst(H: THandle; var Entry: TRunningEntry): Integer; external 'Process32FirstW@kernel32.dll stdcall';
function RunningNext(H: THandle; var Entry: TRunningEntry): Integer; external 'Process32NextW@kernel32.dll stdcall';
function RunningOpen(Access, Inherit, Pid: Cardinal): THandle; external 'OpenProcess@kernel32.dll stdcall';
function RunningImage(H: THandle; Flags: Cardinal; Buffer: String; var Count: Cardinal): Integer; external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function RunningFileInfo(H: THandle; Kind: Integer; var Id: TRunningFileId; Bytes: Cardinal): Integer;
  external 'GetFileInformationByHandleEx@kernel32.dll stdcall';
function RunningPid(H: THandle): Cardinal; external 'GetProcessId@kernel32.dll stdcall';
function RunningSelf(): Cardinal; external 'GetCurrentProcessId@kernel32.dll stdcall';
function RunningSessionId(Pid: Cardinal; var Session: Cardinal): Integer; external 'ProcessIdToSessionId@kernel32.dll stdcall';
procedure RunningNow(var Time: Int64); external 'GetSystemTimeAsFileTime@kernel32.dll stdcall';
function RunningTimes(H: THandle; var Created, Stopped, Kernel, UserTime: Int64): Integer; external 'GetProcessTimes@kernel32.dll stdcall';
function RunningWait(H: THandle; Timeout: Cardinal): Cardinal; external 'WaitForSingleObject@kernel32.dll stdcall';
function RunningCode(H: THandle; var Code: Cardinal): Integer; external 'GetExitCodeProcess@kernel32.dll stdcall';
function RunningEnum(Callback, Param: NativeInt): Integer; external 'EnumWindows@user32.dll stdcall';
function RunningThread(H: HWND; var Pid: Cardinal): Cardinal; external 'GetWindowThreadProcessId@user32.dll stdcall';
function RunningOwner(H: HWND; Cmd: Cardinal): HWND; external 'GetWindow@user32.dll stdcall';
function RunningStyle(H: HWND; Index: Integer): Integer; external 'GetWindowLongW@user32.dll stdcall';
function RunningClass(H: HWND; Buffer: String; Count: Integer): Integer; external 'GetClassNameW@user32.dll stdcall';
function RunningSend(H: HWND; Msg: Cardinal; Pid: NativeUInt; Phase: NativeInt; Flags, Timeout: Cardinal; var Reply: NativeUInt): NativeInt;
  external 'SendMessageTimeoutW@user32.dll stdcall';

procedure RunningUnknown();
begin
  RaiseException('Не удалось подтвердить, какой экземпляр Highlight запущен.');
end;

function RunningPath(H: THandle): String;
var N: Cardinal;
begin
  N := 32768;
  SetLength(Result, N);
  if RunningImage(H, 0, Result, N) = 0 then RunningUnknown();
  SetLength(Result, N);
end;

function RunningId(H: THandle): TRunningFileId;
begin
  { FileIdInfo includes the full 128-bit file ID, also on ReFS. }
  if RunningFileInfo(H, 18, Result, 24) = 0 then RunningUnknown();
end;

function SameRunningFile(A, B: TRunningFileId): Boolean;
begin
  Result := (A.Volume = B.Volume) and (A.LowPart = B.LowPart) and (A.HighPart = B.HighPart);
end;

function RunningOwned(ProcessHandle: THandle): Boolean;
var Path: String; Image: THandle;
begin
  Result := False;
  Path := RunningPath(ProcessHandle);
  if not Eq(Path, Owned(0)) then exit;
  { The installed image stays pinned. A case-insensitive path match alone
    cannot distinguish two directories whose names differ only in case. }
  Image := OpenFileNative(Path, $80, 7, 0, 3, $00200000, 0);
  if Image = THandle(-1) then RunningUnknown();
  try
    Result := SameRunningFile(RunningId(Handles[0]), RunningId(Image));
  finally
    CloseNative(Image);
  end;
end;

function RunningVisit(H: HWND; Param: NativeInt): Integer;
var Pid, Tid: Cardinal; Name: String; N: Integer;
begin
  Result := 1;
  Tid := RunningThread(H, Pid);
  if (Tid = 0) or (Pid <> SearchingPid) then exit;
  if (RunningOwner(H, 4) <> 0) or (RunningStyle(H, -20) <> $80) then exit;
  SetLength(Name, 80);
  N := RunningClass(H, Name, 80);
  if Copy(Name, 1, N) <> 'HighlightExperiment' then exit;
  if FoundHost <> 0 then MultipleHosts := True;
  FoundHost := H;
  FoundThread := Tid;
end;

procedure FindRunningHost(Pid: Cardinal);
begin
  SearchingPid := Pid;
  FoundHost := 0;
  MultipleHosts := False;
  if RunningEnum(CreateCallback(@RunningVisit), 0) = 0 then RunningUnknown();
  if MultipleHosts or (FoundHost = 0) then RunningUnknown();
end;

procedure InspectRunning(Pid: Cardinal; BeforeSnapshot: Int64; MustBeGone: Boolean);
var H: THandle; Session: Cardinal; N: Integer; Created, Stopped, Kernel, UserTime: Int64;
begin
  { SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION. }
  H := RunningOpen($101000, 0, Pid);
  if H = 0 then RunningUnknown();
  try
    case RunningWait(H, 0) of
      0: exit;
      258: begin end;
    else
      RunningUnknown();
    end;
    if not RunningOwned(H) then exit;
    if MustBeGone then RaiseException('Highlight снова запущен.');
    if (RunningTimes(H, Created, Stopped, Kernel, UserTime) = 0) or
       (Created > BeforeSnapshot) or (RunningPid(H) <> Pid) then RunningUnknown();
    if RunningSessionId(Pid, Session) = 0 then RunningUnknown();
    if Session <> RunningSession then RaiseException('Эта копия Highlight работает в другом сеансе Windows.');
    FindRunningHost(Pid);
    N := GetArrayLength(RunningTargets);
    SetArrayLength(RunningTargets, N + 1);
    RunningTargets[N].Pid := Pid;
    RunningTargets[N].Host := FoundHost;
    RunningTargets[N].Tid := FoundThread;
    RunningTargets[N].ProcessHandle := H;
    H := 0;
  finally
    if H <> 0 then CloseNative(H);
  end;
end;

procedure ScanRunning(MustBeGone: Boolean);
var Snapshot: THandle; Entry: TRunningEntry; BeforeSnapshot: Int64; Name: String; I: Integer;
begin
  if RunningSessionId(RunningSelf(), RunningSession) = 0 then RunningUnknown();
  RunningNow(BeforeSnapshot);
  Snapshot := RunningSnapshot(2, 0);
  if Snapshot = THandle(-1) then RunningUnknown();
  try
    Entry.Bytes := 568;
    if RunningFirst(Snapshot, Entry) = 0 then RunningUnknown();
    repeat
      Name := '';
      for I := 0 to 259 do begin
        if Entry.Image[I] = #0 then break;
        Name := Name + Entry.Image[I];
      end;
      if Eq(Name, 'highlight.exe') then InspectRunning(Entry.Pid, BeforeSnapshot, MustBeGone);
    until RunningNext(Snapshot, Entry) = 0;
    if DLLGetLastError() <> 18 then RunningUnknown(); { ERROR_NO_MORE_FILES }
  finally
    CloseNative(Snapshot);
  end;
end;

procedure RequestRunning(Phase: Integer);
var I: Integer; Target: TRunningTarget; Reply: NativeUInt;
begin
  for I := 0 to GetArrayLength(RunningTargets) - 1 do begin
    Target := RunningTargets[I];
    FindRunningHost(Target.Pid);
    if (FoundHost <> Target.Host) or (FoundThread <> Target.Tid) or
       (RunningPid(Target.ProcessHandle) <> Target.Pid) or
       not RunningOwned(Target.ProcessHandle) or
       (RunningWait(Target.ProcessHandle, 0) <> 258) then RunningUnknown();
    { WM_APP + 17, SMTO_BLOCK | SMTO_ABORTIFHUNG. No pointers across processes. }
    Reply := 0;
    if RunningSend(Target.Host, $8011, Target.Pid, Phase, 3, 2000, Reply) = 0 then
      RaiseException('Highlight не ответил на запрос завершения.');
    case Reply of
      1: Log(Format('Highlight: PID %d, этап %d подтверждён.', [Target.Pid, Phase]));
      2: RaiseException('В Highlight есть несохранённая разметка. Выберите доступную папку черновиков в настройках и сохраните работу клавишей Esc.');
      3: RaiseException('Highlight занят. Завершите текущее действие в приложении.');
    else
      RunningUnknown();
    end;
  end;
end;

procedure WaitRunning();
var I: Integer; Code: Cardinal; H: THandle;
begin
  for I := 0 to GetArrayLength(RunningTargets) - 1 do begin
    H := RunningTargets[I].ProcessHandle;
    if RunningWait(H, 5000) <> 0 then RaiseException('Highlight не завершился за отведённое время.');
    if (RunningCode(H, Code) = 0) or (Code <> 0) then RaiseException('Не удалось подтвердить штатный выход из Highlight.');
    Log(Format('Highlight: подтверждён выход PID %d.', [RunningTargets[I].Pid]));
  end;
end;

procedure ReleaseRunning();
var I: Integer;
begin
  for I := 0 to GetArrayLength(RunningTargets) - 1 do CloseNative(RunningTargets[I].ProcessHandle);
  SetArrayLength(RunningTargets, 0);
end;
