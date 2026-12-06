$ErrorActionPreference = "Stop"

Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class HudSmokeInput {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct Mouse {
        public int X, Y, Data;
        public uint Flags, Time;
        public UIntPtr ExtraInfo;
    }
    [StructLayout(LayoutKind.Sequential)] struct Keyboard {
        public ushort Key, Scan;
        public uint Flags, Time;
        public UIntPtr ExtraInfo;
    }
    [StructLayout(LayoutKind.Explicit)] struct InputData {
        [FieldOffset(0)] public Mouse Mouse;
        [FieldOffset(0)] public Keyboard Keyboard;
    }
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint Type; public InputData Data; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, Input[] inputs, int size);

    static void Dispatch(Input input) {
        if (SendInput(1, new Input[] { input }, Marshal.SizeOf(typeof(Input))) != 1)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "Isolated HUD SendInput failed");
    }
    public static void MouseEvent(uint flags, int delta) {
        Dispatch(new Input { Type = 0, Data = new InputData { Mouse = new Mouse { Flags = flags, Data = delta } } });
    }
    public static void KeyEvent(ushort key, bool down) {
        Dispatch(new Input { Type = 1, Data = new InputData { Keyboard = new Keyboard { Key = key, Flags = down ? 0u : 2u } } });
    }
}
"@

try {
    $request = ConvertFrom-Json -InputObject ([Console]::In.ReadToEnd())
    $owner = [IntPtr]([long]$request[0])
    $dipWidth = [double]$request[1]
    $dipHeight = [double]$request[2]
    $null = [HudSmokeInput]::SetProcessDpiAwarenessContext([IntPtr](-4))
    $client = New-Object HudSmokeInput+Rect
    if (-not [HudSmokeInput]::GetClientRect($owner, [ref]$client)) { throw "Could not read the isolated Windows window" }
    $keyCodes = @{ Tab = 0x09; Enter = 0x0d; Escape = 0x1b; a = 0x41; Alt = 0x12; Control = 0x11; Shift = 0x10 }
    $heldKeys = @{}
    $leftDown = $false
    foreach ($event in $request[3]) {
        if ([HudSmokeInput]::GetForegroundWindow() -ne $owner) { throw "Focus is outside the isolated Windows smoke window" }
        $type = $event.type
        if ($type -in @("move", "down", "up", "wheel")) {
            $point = New-Object HudSmokeInput+Point
            $point.X = [int][Math]::Round($event.x * $client.Right / $dipWidth)
            $point.Y = [int][Math]::Round($event.y * $client.Bottom / $dipHeight)
            if (-not [HudSmokeInput]::ClientToScreen($owner, [ref]$point)) { throw "Could not locate the isolated Windows window" }
            $underPointer = [HudSmokeInput]::WindowFromPoint($point)
            if ($underPointer -ne $owner -and [HudSmokeInput]::GetAncestor($underPointer, 2) -ne $owner) {
                throw "Pointer is outside the isolated Windows smoke window"
            }
            if (-not [HudSmokeInput]::SetCursorPos($point.X, $point.Y)) { throw "Could not move the Windows test pointer" }
        }
        switch ($type) {
            "down" { [HudSmokeInput]::MouseEvent(2, 0); $leftDown = $true }
            "up" { [HudSmokeInput]::MouseEvent(4, 0); $leftDown = $false }
            "wheel" { [HudSmokeInput]::MouseEvent(0x0800, [int]$event.value) }
            "key" {
                $code = $keyCodes[$event.key]
                [HudSmokeInput]::KeyEvent($code, $true)
                $heldKeys[$event.key] = $code
                [HudSmokeInput]::KeyEvent($code, $false)
                $heldKeys.Remove($event.key)
            }
            "keyDown" {
                $code = $keyCodes[$event.key]
                [HudSmokeInput]::KeyEvent($code, $true)
                $heldKeys[$event.key] = $code
            }
            "keyUp" {
                [HudSmokeInput]::KeyEvent($keyCodes[$event.key], $false)
                $heldKeys.Remove($event.key)
            }
        }
        Start-Sleep -Milliseconds 25
    }
} finally {
    if ($leftDown) { [HudSmokeInput]::MouseEvent(4, 0) }
    foreach ($code in $heldKeys.Values) { [HudSmokeInput]::KeyEvent($code, $false) }
}
