#Requires AutoHotkey v2.0

; ─────────────────────────────────────────────────────────────────
;  hyprlent — Hyprland-like window management for Windows
; ─────────────────────────────────────────────────────────────────
;
;  Hotkeys use scan codes (physical key positions, layout-independent)
;  Ergo-L → QWERTY equivalent :  R=J  I=L  D=I  T=K
;
;  Directional focus + resize   (Win+Shift)
;    Win+Shift+R/I  →  scroll left/right (niri-style: target fills monitor, others slide off)
;    Win+Shift+D/T  →  widen / narrow active window  (1/3 → 1/2 → 2/3 → full)
;
;  Window reorder      (Win+Ctrl)
;    Win+Ctrl+R         →  move active window one slot left  in the strip
;    Win+Ctrl+I         →  move active window one slot right in the strip
; ─────────────────────────────────────────────────────────────────

; ── Focus / resize ───────────────────────────────────────────────
#+SC024:: FocusDirection("left")    ; Ergo-L R  (QWERTY J)
#+SC026:: FocusDirection("right")   ; Ergo-L I  (QWERTY L)
#+SC017:: ResizeWindow("grow")      ; Ergo-L D  (QWERTY I)
#+SC025:: ResizeWindow("shrink")    ; Ergo-L T  (QWERTY K)

; ── Reorder ──────────────────────────────────────────────────────
^#SC024:: SwapWindow("left")        ; Ergo-L R  (QWERTY J)
^#SC026:: SwapWindow("right")       ; Ergo-L I  (QWERTY L)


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

; Returns the HMONITOR for a given window.
GetWindowMonitor(hwnd) {
    return DllCall("MonitorFromWindow", "Ptr", hwnd, "UInt", 2, "Ptr")
}

global g_workspaces   := Map()   ; HMONITOR (Ptr) → Array of HWNDs, left-to-right
global g_windowMonitor := Map()  ; HWND (Ptr)     → HMONITOR (logical ownership)
global g_windowWidth  := Map()   ; HWND (Ptr)     → width fraction (1/3 | 1/2 | 2/3 | 1)

; ── Animation engine ──────────────────────────────────────────────
; g_anims : hwnd → { x1,y1,w1,h1, x2,y2,w2,h2, t0, dur }
global g_anims := Map()
global ANIM_DUR := 120   ; ms — tweak to taste

; Ease-in-out cubic  (0 → 0, 1 → 1, smooth at both ends)
_Ease(t) => t < 0.5 ? 4*t*t*t : 1 - (-2*t+2)**3/2

; Schedule a smooth move for one window.
; Calling again mid-flight updates the target immediately (interrupt-safe).
_AnimStart(hwnd, x2, y2, w2, h2) {
    global g_anims, ANIM_DUR
    if g_anims.Has(hwnd) {
        ; already moving — start from current position to avoid jump
        a := g_anims[hwnd]
        t := Min((A_TickCount - a.t0) / a.dur, 1.0)
        e := _Ease(t)
        x1 := Round(a.x1 + (a.x2 - a.x1) * e)
        y1 := Round(a.y1 + (a.y2 - a.y1) * e)
        w1 := Round(a.w1 + (a.w2 - a.w1) * e)
        h1 := Round(a.h1 + (a.h2 - a.h1) * e)
    } else {
        try WinGetPos(&x1, &y1, &w1, &h1, "ahk_id " hwnd)
        catch
            return
    }
    g_anims[hwnd] := {x1:x1, y1:y1, w1:w1, h1:h1,
                      x2:x2, y2:y2, w2:w2, h2:h2,
                      t0: A_TickCount, dur: ANIM_DUR}
    SetTimer(_AnimTick, 16)
}

_AnimTick() {
    global g_anims
    ; SWP flags: NOZORDER(4)|NOACTIVATE(10)|ASYNCWINDOWPOS(4000)
    ; ASYNCWINDOWPOS posts the move without waiting for the window's thread —
    ; critical for Chrome/Electron which have slow message queues.
    static SWP := 0x4014
    allDone := true
    for hwnd, a in g_anims.Clone() {
        t := (A_TickCount - a.t0) / a.dur
        if t >= 1.0 {
            DllCall("SetWindowPos", "Ptr", hwnd, "Ptr", 0,
                "Int", a.x2, "Int", a.y2, "Int", a.w2, "Int", a.h2, "UInt", SWP)
            g_anims.Delete(hwnd)
        } else {
            e := _Ease(t)
            DllCall("SetWindowPos", "Ptr", hwnd, "Ptr", 0,
                "Int", Round(a.x1+(a.x2-a.x1)*e),
                "Int", Round(a.y1+(a.y2-a.y1)*e),
                "Int", Round(a.w1+(a.w2-a.w1)*e),
                "Int", Round(a.h1+(a.h2-a.h1)*e), "UInt", SWP)
            allDone := false
        }
    }
    if allDone
        SetTimer(_AnimTick, 0)
}

; Scrolls left or right in niri style:
; windows on the same monitor live in a persistent ordered strip; the target
; fills the monitor and all neighbours slide off-screen to the sides.
; New windows are appended to the right of the strip.  No wrap at edges.
; dir ∈ { "left", "right" }
FocusDirection(dir) {

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    curMon := GetWindowMonitor(curHwnd)

    ; ── Get monitor work area ─────────────────────────────────────
    GetMonitorWorkArea(curHwnd, &monLeft, &monTop, &monRight, &monBottom)
    monW := monRight  - monLeft
    monH := monBottom - monTop

    ; ── Prune closed/invalid windows from all workspaces ─────────
    ; We track logical ownership in g_windowMonitor so we never rely on
    ; MonitorFromWindow for windows we have already repositioned off-screen.
    for mon, ws in g_workspaces {
        pruned := []
        for hwnd in ws {
            try {
                if IsValidTarget(hwnd) {
                    pruned.Push(hwnd)
                    continue
                }
            } catch {
            }
            ; window gone or invalid — release ownership
            if g_windowMonitor.Has(hwnd)
                g_windowMonitor.Delete(hwnd)
        }
        g_workspaces[mon] := pruned
    }

    if !g_workspaces.Has(curMon)
        g_workspaces[curMon] := []

    ; ── Discover new windows on curMon not yet owned ─────────────
    newWindows := []
    for hwnd in WinGetList() {
        try {
            if !IsValidTarget(hwnd)
                continue
            if g_windowMonitor.Has(hwnd)
                continue            ; already owned by some workspace
            if GetWindowMonitor(hwnd) != curMon
                continue
            WinGetPos(&wx, &wy, &ww, &wh, "ahk_id " hwnd)
        } catch {
            continue
        }
        newWindows.Push({hwnd: hwnd, midX: wx + ww / 2})
    }

    ; Sort new windows by centre X ascending (insertion sort)
    loop newWindows.Length - 1 {
        i := A_Index
        loop newWindows.Length - i {
            j := i + A_Index - 1
            if newWindows[j].midX > newWindows[j + 1].midX {
                tmp             := newWindows[j]
                newWindows[j]   := newWindows[j + 1]
                newWindows[j+1] := tmp
            }
        }
    }

    ; Append new windows to the right and register ownership
    for entry in newWindows {
        g_workspaces[curMon].Push(entry.hwnd)
        g_windowMonitor[entry.hwnd] := curMon
    }

    ; Edge-case guard: ensure the active window is owned by curMon
    if !g_windowMonitor.Has(curHwnd) {
        g_workspaces[curMon].Push(curHwnd)
        g_windowMonitor[curHwnd] := curMon
    }

    ws := g_workspaces[curMon]

    ; ── Navigate ─────────────────────────────────────────────────
    curIdx := 0
    for idx, hwnd in ws {
        if hwnd = curHwnd {
            curIdx := idx
            break
        }
    }

    if curIdx = 0
        return

    targetIdx := (dir = "left") ? curIdx - 1 : curIdx + 1

    ; Clamp at edges — do nothing if already at boundary
    if targetIdx < 1 || targetIdx > ws.Length
        return

    ; ── Activate target ──────────────────────────────────────────
    targetHwnd := ws[targetIdx]
    if WinGetMinMax("ahk_id " targetHwnd) = -1
        WinRestore("ahk_id " targetHwnd)
    WinActivate("ahk_id " targetHwnd)

    ; ── Reposition strip ─────────────────────────────────────────
    RepositionStrip(ws, targetIdx, monLeft, monTop, monW, monH)
}


; Cycles the active window's width through 1/3 → 1/2 → 2/3 → full
; and immediately repositions the strip.
; dir ∈ { "grow", "shrink" }
ResizeWindow(dir) {
    global g_workspaces, g_windowWidth

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    steps   := [1/3, 1/2, 2/3, 1.0]
    curFrac := g_windowWidth.Has(curHwnd) ? g_windowWidth[curHwnd] : 0.5

    stepIdx := 2   ; default: 1/2
    for i, s in steps {
        if Abs(s - curFrac) < 0.01 {
            stepIdx := i
            break
        }
    }

    newStepIdx := Max(1, Min(steps.Length, stepIdx + (dir = "grow" ? 1 : -1)))
    g_windowWidth[curHwnd] := steps[newStepIdx]

    curMon := GetWindowMonitor(curHwnd)
    if !g_workspaces.Has(curMon)
        return

    ws := g_workspaces[curMon]
    wsIdx := 0
    for idx, hwnd in ws {
        if hwnd = curHwnd {
            wsIdx := idx
            break
        }
    }
    if wsIdx = 0
        return

    GetMonitorWorkArea(curHwnd, &monLeft, &monTop, &monRight, &monBottom)
    monW := monRight - monLeft
    monH := monBottom - monTop

    RepositionStrip(ws, wsIdx, monLeft, monTop, monW, monH)
}


; Lays out all windows in the strip so they fill exactly the monitor width.
; The focused window (targetIdx) gets its stored fraction of monW.
; All other windows split the remaining space in equal shares.
; The last window absorbs any rounding remainder (≤ n−1 px, imperceptible).
RepositionStrip(ws, targetIdx, monLeft, monTop, monW, monH) {
    global g_windowWidth

    n := ws.Length
    if n = 0
        return

    if n = 1 {
        _AnimStart(ws[1], monLeft, monTop, monW, monH)
        return
    }

    focusFrac := g_windowWidth.Has(ws[targetIdx]) ? g_windowWidth[ws[targetIdx]] : 0.5
    focusW    := Round(focusFrac * monW)
    focusW    := Min(focusW, monW - (n - 1))   ; every other window gets ≥ 1 px
    otherW    := (monW - focusW) // (n - 1)

    x := monLeft
    for i, hwnd in ws {
        if i = n                 ; last window absorbs rounding remainder
            w := monLeft + monW - x
        else if i = targetIdx
            w := focusW
        else
            w := otherW
        _AnimStart(hwnd, x, monTop, w, monH)
        x += w
    }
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

; Moves the active window one slot left or right in the strip,
; swapping it with its neighbour.  No wrap at edges.
; dir ∈ { "left", "right" }
SwapWindow(dir) {
    global g_workspaces

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    curMon := GetWindowMonitor(curHwnd)
    if !g_workspaces.Has(curMon)
        return

    ws := g_workspaces[curMon]

    curIdx := 0
    for idx, hwnd in ws {
        if hwnd = curHwnd {
            curIdx := idx
            break
        }
    }
    if curIdx = 0
        return

    swapIdx := (dir = "left") ? curIdx - 1 : curIdx + 1
    if swapIdx < 1 || swapIdx > ws.Length
        return

    tmp           := ws[curIdx]
    ws[curIdx]    := ws[swapIdx]
    ws[swapIdx]   := tmp
    g_workspaces[curMon] := ws

    GetMonitorWorkArea(curHwnd, &monLeft, &monTop, &monRight, &monBottom)
    monW := monRight - monLeft
    monH := monBottom - monTop

    ; curHwnd has moved to swapIdx — reposition with it still as focus
    RepositionStrip(ws, swapIdx, monLeft, monTop, monW, monH)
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
    DllCall("winmm\timeEndPeriod", "UInt", 1)
    return 0
}

; 1ms timer resolution — required for smooth 60fps SetTimer animations.
DllCall("winmm\timeBeginPeriod", "UInt", 1)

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
