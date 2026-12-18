{ Registry-only transaction. Do not delete a whole key containing foreign data. }
function StartRemovalTx(Attrs, Uow: NativeUInt; Options, Level, Flags, Timeout: Cardinal;
  Description: NativeUInt): THandle; external 'CreateTransaction@ktmw32.dll stdcall';
function CommitRemovalTx(Tx: THandle): Integer; external 'CommitTransaction@ktmw32.dll stdcall';
function OpenRemovalKey(Base: NativeInt; Name: String; Options, Access: Cardinal;
  var H: NativeUInt; Tx: THandle; Reserved: NativeUInt): Integer;
  external 'RegOpenKeyTransactedW@advapi32.dll stdcall';
function DeleteRemovalKey(Base: NativeInt; Name: String; View, Reserved: Cardinal;
  Tx: THandle; Param: NativeUInt): Integer; external 'RegDeleteKeyTransactedW@advapi32.dll stdcall';
function ReadRemovalValue(H: NativeUInt; Name: String; Reserved: NativeUInt; var Kind: Cardinal;
  Buffer: String; var Bytes: Cardinal): Integer; external 'RegQueryValueExW@advapi32.dll stdcall';

procedure RegistrationFailure();
begin
  RaiseException('Не удалось проверить или удалить регистрацию Highlight. Проверьте права доступа к записи приложения.');
end;

procedure CheckRemovalValue(H: NativeUInt; Name, Expected: String);
var Value: String; Bytes, Kind: Cardinal;
begin
  SetLength(Value, Length(Expected) + 1);
  Bytes := Length(Value) * 2;
  if ReadRemovalValue(H, Name, 0, Kind, Value, Bytes) <> 0 then RegistrationFailure();
  if (Kind <> 1) or (Bytes <> (Length(Expected) + 1) * 2) or
     (Value <> Expected + #0) then RegistrationFailure();
end;

procedure RemoveOwnedValue(H: NativeUInt; Name: String);
begin
  if RegDropHeld(H, Name) <> 0 then RegistrationFailure();
end;

procedure StageRegistrationRemoval(Tx: THandle);
var H: NativeUInt; I: Integer; Subkeys, Values: Cardinal;
begin
  { HKCU, DELETE | KEY_WOW64_64KEY | KEY_QUERY_VALUE | KEY_SET_VALUE. }
  if OpenRemovalKey(-2147483647, Key, 0, $10103, H, Tx, 0) <> 0 then RegistrationFailure();
  try
    CheckRemovalValue(H, 'InstallLocation', ExpandConstant('{app}'));
    for I := 0 to 2 do CheckRemovalValue(H, 'Owned' + IntToStr(I), Receipts[I]);
    for I := 0 to 2 do RemoveOwnedValue(H, 'Owned' + IntToStr(I));
    RemoveOwnedValue(H, 'DisplayName');
    RemoveOwnedValue(H, 'DisplayVersion');
    RemoveOwnedValue(H, 'Publisher');
    RemoveOwnedValue(H, 'DisplayIcon');
    RemoveOwnedValue(H, 'InstallLocation');
    RemoveOwnedValue(H, 'EstimatedSize');
    RemoveOwnedValue(H, 'UninstallString');
    if RegInfoHeld(H, 0, 0, 0, Subkeys, 0, 0, Values, 0, 0, 0, 0) <> 0 then RegistrationFailure();
    if (Subkeys = 0) and (Values = 0) then
      if DeleteRemovalKey(-2147483647, Key, $100, 0, Tx, 0) <> 0 then RegistrationFailure();
  finally
    RegCloseHeld(H);
  end;
end;
