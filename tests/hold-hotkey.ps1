# Run in a separate PowerShell window on the interactive test desktop.
param(
    [ValidateSet('Z', 'S', 'F10')][string]$Key = 'Z',
    [ValidateRange(1, 120)][int]$Seconds = 45,
    [switch]$CheckOnly
)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class HighlightHotkeyReceiver {
    const int Id = 1;
    const uint HotkeyMessage = 0x0312;
    const uint NoRepeat = 0x4000;

    [StructLayout(LayoutKind.Sequential)]
    struct Message {
        public IntPtr hwnd;
        public uint message;
        public UIntPtr wParam;
        public IntPtr lParam;
        public uint timestamp;
        public int x, y;
        public uint reserved;
    }

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);
    [DllImport("user32.dll", SetLastError = true)]
    static extern bool UnregisterHotKey(IntPtr hwnd, int id);
    [DllImport("user32.dll", EntryPoint = "PeekMessageW")]
    static extern bool PeekMessage(out Message message, IntPtr hwnd, uint min, uint max, uint flags);

    public static int Run(string label, uint key, uint modifiers, int seconds, bool checkOnly) {
        // Ensure this thread has a message queue before registering a thread hotkey.
        Message msg;
        PeekMessage(out msg, IntPtr.Zero, HotkeyMessage, HotkeyMessage, 0);
        int count = 0;
        if (!RegisterHotKey(IntPtr.Zero, Id, modifiers | NoRepeat, key))
            throw new Win32Exception(Marshal.GetLastWin32Error(), label + " not registered");
        try {
            Console.WriteLine("REGISTERED " + label);
            if (!checkOnly) {
                var timer = Stopwatch.StartNew();
                long chord = ((long)key << 16) | modifiers;
                while (timer.Elapsed.TotalSeconds < seconds) {
                    while (timer.Elapsed.TotalSeconds < seconds &&
                           PeekMessage(out msg, new IntPtr(-1), HotkeyMessage, HotkeyMessage, 1)) {
                        if (msg.message == HotkeyMessage && msg.wParam.ToUInt64() == Id &&
                            msg.lParam.ToInt64() == chord) {
                            Console.WriteLine("RECEIVED #{0} {1}", ++count, label);
                        }
                    }
                    Thread.Sleep(10);
                }
            }
        } finally {
            if (!UnregisterHotKey(IntPtr.Zero, Id))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Cannot unregister test hotkey");
            Console.WriteLine("RELEASED " + label);
        }
        return count;
    }
}
'@
try {
    $vk = switch ($Key) { 'Z' { 0x5A } 'S' { 0x53 } 'F10' { 0x79 } }
    # F10 is a separate diagnostic chord; it does not test Highlight's registration.
    $label = if ($Key -eq 'F10') { 'Ctrl+Alt+Shift+F10' } else { 'Ctrl+Win+' + $Key.ToUpperInvariant() }
    $mods = if ($Key -eq 'F10') { 7 } else { 10 }
    $count = [HighlightHotkeyReceiver]::Run($label, [uint32]$vk, [uint32]$mods, $Seconds, $CheckOnly.IsPresent)
    if (-not $CheckOnly) {
        "Received by test handler: $count"
        if ($count -eq 0) { exit 1 }
    }
} catch {
    $cause = $_.Exception.GetBaseException()
    if ($cause -is [System.ComponentModel.Win32Exception]) {
        [Console]::Error.WriteLine("{0}; Win32={1}", $cause.Message, $cause.NativeErrorCode)
    } else {
        [Console]::Error.WriteLine($cause.Message)
    }
    exit 2
}
exit 0
