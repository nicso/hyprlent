#Requires AutoHotkey v2.0

; ─────────────────────────────────────────────────────────────────
;  hyprlent — Hyprland-like window management for Windows
; ─────────────────────────────────────────────────────────────────
;
;  Ergo-L nav keys :  R=left  I=right  D=up  T=down
;
;  Directional focus   (Win+Shift)
;    Win+Shift+R/I/D/T  →  focus in direction
;
;  Window snap         (Win+Ctrl)
;    Win+Ctrl+R         →  left half
;    Win+Ctrl+I         →  right half
;    Win+Ctrl+D         →  top half
;    Win+Ctrl+T         →  bottom half
;    Win+Ctrl+D+R       →  top-left quarter
;    Win+Ctrl+D+I       →  top-right quarter
;    Win+Ctrl+T+R       →  bottom-left quarter
;    Win+Ctrl+T+I       →  bottom-right quarter
; ─────────────────────────────────────────────────────────────────

; ── Focus ────────────────────────────────────────────────────────
#+r:: FocusDirection("left")
#+i:: FocusDirection("right")
#+d:: FocusDirection("up")
#+t:: FocusDirection("down")

; ── Snap ─────────────────────────────────────────────────────────
; Snaps immediately on keydown. Hold the primary key to get a half,
; then press a perpendicular key while still holding to refine to a quarter.
;   e.g. hold R → left half ;  then add D → top-left quarter
^#r:: SnapWindow("r")
^#i:: SnapWindow("i")
^#d:: SnapWindow("d")
^#t:: SnapWindow("t")


; ── Helpers ───────────────────────────────────────────────────────

; Returns true if the window should be considered as a focus target.
IsValidTarget(hwnd) {
    ; Must not be minimised
    if WinGetMinMax("ahk_id " hwnd) = -1
        return false

    ; Must have a visible, non-child style
    style := WinGetStyle("ahk_id " hwnd)
    if !(style & 0x10000000)    ; WS_VISIBLE
        return false
    if  (style & 0x20000000)    ; WS_CHILD  — skip embedded controls
        return false

    ; Skip tool windows (system trays, tooltips…)
    ; unless they also carry WS_EX_APPWINDOW (user-visible float panels)
    exStyle := WinGetExStyle("ahk_id " hwnd)
    if (exStyle & 0x00000080) && !(exStyle & 0x00040000)  ; TOOLWINDOW && !APPWINDOW
        return false

    ; Must have a title
    if WinGetTitle("ahk_id " hwnd) = ""
        return false

    return true
}


; Returns true if hwnd is the topmost window at its own centre point.
; Uses WindowFromPoint to detect windows fully hidden behind others.
IsVisibleAtCenter(hwnd, wx, wy, ww, wh) {
    midX := wx + ww // 2
    midY := wy + wh // 2
    hAtPoint := DllCall("WindowFromPoint",
        "Int64", (midY << 32) | (midX & 0xFFFFFFFF), "Ptr")
    hRoot := DllCall("GetAncestor", "Ptr", hAtPoint, "UInt", 2, "Ptr") ; GA_ROOT
    return hRoot = hwnd
}

; Moves focus to the nearest visible window in the given direction.
; Only windows whose centre point is not covered by another window are considered.
; dir ∈ { "left", "right", "up", "down" }
FocusDirection(dir) {

    try {
        curHwnd := WinGetID("A")
        WinGetPos(&cx, &cy, &cw, &ch, "ahk_id " curHwnd)
    } catch {
        return
    }

    curMidX := cx + cw / 2
    curMidY := cy + ch / 2

    bestHwnd  := 0
    bestScore := 0x7FFFFFFF

    for hwnd in WinGetList() {
        if hwnd = curHwnd
            continue
        try {
            if !IsValidTarget(hwnd)
                continue
            WinGetPos(&wx, &wy, &ww, &wh, "ahk_id " hwnd)
        } catch {
            continue
        }

        ; Skip windows hidden behind others
        if !IsVisibleAtCenter(hwnd, wx, wy, ww, wh)
            continue

        wMidX := wx + ww / 2
        wMidY := wy + wh / 2
        dx    := wMidX - curMidX
        dy    := wMidY - curMidY

        ; Centre-based directional gate
        if (dir = "left"  && dx >= 0) || (dir = "right" && dx <= 0)
            || (dir = "up" && dy >= 0) || (dir = "down"  && dy <= 0)
            continue

        score := (dir = "left" || dir = "right")
            ? Abs(dx) + Abs(dy) * 2
            : Abs(dy) + Abs(dx) * 2

        if score < bestScore {
            bestScore := score
            bestHwnd  := hwnd
        }
    }

    if bestHwnd
        WinActivate("ahk_id " bestHwnd)
}


; ── Window snap ───────────────────────────────────────────────────

; Returns the work area (excludes taskbar) of the monitor containing hwnd.
GetMonitorWorkArea(hwnd, &mLeft, &mTop, &mRight, &mBottom) {
    hMon := DllCall("MonitorFromWindow", "Ptr", hwnd, "UInt", 2, "Ptr")
    info := Buffer(40, 0)
    NumPut("UInt", 40, info, 0)          ; cbSize
    DllCall("GetMonitorInfo", "Ptr", hMon, "Ptr", info)
    ; MONITORINFOEX layout: cbSize(4) + rcMonitor(16) + rcWork(16) + dwFlags(4)
    mLeft   := NumGet(info, 20, "Int")
    mTop    := NumGet(info, 24, "Int")
    mRight  := NumGet(info, 28, "Int")
    mBottom := NumGet(info, 32, "Int")
}

; Snaps the active window to a half or quarter of its monitor.
; key    : the snap key that was just pressed (r/i/d/t)
; Other snap keys already held are detected via GetKeyState.
SnapWindow(key) {
    try {
        hwnd := WinGetID("A")
    } catch {
        return
    }

    hasLeft  := (key = "r") || GetKeyState("r", "P")
    hasRight := (key = "i") || GetKeyState("i", "P")
    hasUp    := (key = "d") || GetKeyState("d", "P")
    hasDown  := (key = "t") || GetKeyState("t", "P")

    ; ── get monitor work area ────────────────────────────────────
    GetMonitorWorkArea(hwnd, &mLeft, &mTop, &mRight, &mBottom)
    mW := mRight  - mLeft
    mH := mBottom - mTop

    ; ── compute snap rect ────────────────────────────────────────
    if hasLeft && !hasRight
        snapX := mLeft,            snapW := mW / 2
    else if hasRight && !hasLeft
        snapX := mLeft + mW / 2,   snapW := mW / 2
    else
        snapX := mLeft,            snapW := mW

    if hasUp && !hasDown
        snapY := mTop,             snapH := mH / 2
    else if hasDown && !hasUp
        snapY := mTop  + mH / 2,   snapH := mH / 2
    else
        snapY := mTop,             snapH := mH

    ; ── apply ────────────────────────────────────────────────────
    if WinGetMinMax("ahk_id " hwnd) = 1
        WinRestore("ahk_id " hwnd)

    WinMove(snapX, snapY, snapW, snapH, "ahk_id " hwnd)
}


; ═══════════════════════════════════════════════════════════════════
;  Focused window border  (Windows 11+, via DWM)
; ═══════════════════════════════════════════════════════════════════
;
;  Colours — format: 0x00BBGGRR  (note: BGR, not RGB)
;    e.g. #33CCFF → R=33 G=CC B=FF → 0x00FFCC33
;
global BORDER_ACTIVE   := 0x00FFCC33   ; bright cyan — active window
global BORDER_INACTIVE := 0xFFFFFFFF   ; DWMWA_COLOR_DEFAULT — restore system default

global g_prevHwnd  := 0
global g_hEvtHook  := 0
global g_hEvtCb    := 0

; Sets the DWM border colour of a window.
SetBorderColor(hwnd, color) {
    DllCall("Dwmapi\DwmSetWindowAttribute",
        "Ptr",  hwnd,
        "UInt", 34,       ; DWMWA_BORDER_COLOR
        "UInt*", color,
        "UInt", 4)
}

; Called by Windows whenever the foreground window changes.
BorderCallback(hHook, event, hwnd, idObject, idChild, thread, time) {
    global g_prevHwnd, BORDER_ACTIVE, BORDER_INACTIVE
    if hwnd = g_prevHwnd
        return
    if g_prevHwnd
        try SetBorderColor(g_prevHwnd, BORDER_INACTIVE)
    if hwnd
        try SetBorderColor(hwnd, BORDER_ACTIVE)
    g_prevHwnd := hwnd
}

; Cleanup: unhook and restore border on exit.
BorderCleanup(reason, code) {
    global g_hEvtHook, g_hEvtCb, g_prevHwnd, BORDER_INACTIVE
    DllCall("UnhookWinEvent", "Ptr", g_hEvtHook)
    CallbackFree(g_hEvtCb)
    if g_prevHwnd
        try SetBorderColor(g_prevHwnd, BORDER_INACTIVE)
    return 0
}

; ── Register the event hook ───────────────────────────────────────
g_hEvtCb   := CallbackCreate(BorderCallback, "Fast", 7)
g_hEvtHook := DllCall("SetWinEventHook",
    "UInt", 0x0003,   ; EVENT_SYSTEM_FOREGROUND  (min)
    "UInt", 0x0003,   ; EVENT_SYSTEM_FOREGROUND  (max)
    "Ptr",  0,        ; hmodWinEventProc
    "Ptr",  g_hEvtCb,
    "UInt", 0,        ; idProcess — all processes
    "UInt", 0,        ; idThread  — all threads
    "UInt", 0,        ; WINEVENT_OUTOFCONTEXT
    "Ptr")

OnExit(BorderCleanup)

; Re-applies the border on the focused window periodically.
; Needed for Electron apps (VSCode, Discord…) that reset DWM attributes
; during their own render cycle.
BorderRefresh() {
    global g_prevHwnd, BORDER_ACTIVE
    if g_prevHwnd
        try SetBorderColor(g_prevHwnd, BORDER_ACTIVE)
}

SetTimer(BorderRefresh, 100)

; Colour the window that's already focused when the script starts.
try {
    _initHwnd := WinGetID("A")
    SetBorderColor(_initHwnd, BORDER_ACTIVE)
    g_prevHwnd := _initHwnd
}
