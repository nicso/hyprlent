#Requires AutoHotkey v2.0

; ─────────────────────────────────────────────────────────────────
;  hyprlent — Hyprland-like window management for Windows
; ─────────────────────────────────────────────────────────────────
;
;  Hotkeys use scan codes (physical key positions, layout-independent)
;  Ergo-L → QWERTY equivalent :  R=J  I=L  D=I  T=K
;
;  Directional focus   (Win+Shift)
;    Win+Shift+R/I  →  scroll left / right in strip
;
;  Resize              (Win+Shift)
;    Win+Shift+D    →  grow focused window  (⅓ → ½ → ⅔ → full / bandeau)
;    Win+Shift+T    →  shrink focused window  (bandeau → ⅔ → ½ → ⅓ → minimise)
;    Win+Shift+1–4  →  set number of visible split tiles
;
;  Monitor focus       (Win+Alt)
;    Win+Alt+R/I    →  move focus to the monitor on the left / right
;    Win+Alt+D/T    →  move focus to the monitor above / below
;
;  Move to monitor     (Win+Alt+Ctrl)
;    Win+Alt+Ctrl+R/I   →  send active window to the monitor on the left / right
;    Win+Alt+Ctrl+D/T   →  send active window to the monitor above / below
;
;  Window reorder      (Win+Ctrl)
;    Win+Ctrl+R/I   →  swap active window one slot left / right in strip
;    Win+Shift+Q    →  close active window
; ─────────────────────────────────────────────────────────────────

; ── Focus / resize ───────────────────────────────────────────────
#+SC024:: FocusDirection("left")    ; Ergo-L R  (QWERTY J)
#+SC026:: FocusDirection("right")   ; Ergo-L I  (QWERTY L)
#+SC017:: ResizeWindow("grow")      ; Ergo-L D  (QWERTY I)
#+SC025:: ResizeWindow("shrink")    ; Ergo-L T  (QWERTY K)

; ── Monitor focus ────────────────────────────────────────────────
!#SC024:: FocusMonitor("left")      ; Ergo-L R  (QWERTY J)
!#SC026:: FocusMonitor("right")     ; Ergo-L I  (QWERTY L)
!#SC017:: FocusMonitor("up")        ; Ergo-L D  (QWERTY I)
!#SC025:: FocusMonitor("down")      ; Ergo-L T  (QWERTY K)

; ── Move to monitor ──────────────────────────────────────────────
^!#SC024:: MoveWindowToMonitor("left")   ; Ergo-L R  (QWERTY J)
^!#SC026:: MoveWindowToMonitor("right")  ; Ergo-L I  (QWERTY L)
^!#SC017:: MoveWindowToMonitor("up")     ; Ergo-L D  (QWERTY I)
^!#SC025:: MoveWindowToMonitor("down")   ; Ergo-L T  (QWERTY K)

; ── Reorder ──────────────────────────────────────────────────────
^#SC024:: SwapWindow("left")        ; Ergo-L R  (QWERTY J)
^#SC026:: SwapWindow("right")       ; Ergo-L I  (QWERTY L)

; ── Tile count ────────────────────────────────────────────────────
#+SC002:: SetTileCount(1)   ; Win+Shift+1
#+SC003:: SetTileCount(2)   ; Win+Shift+2
#+SC004:: SetTileCount(3)   ; Win+Shift+3
#+SC005:: SetTileCount(4)   ; Win+Shift+4

; ── Window management ─────────────────────────────────────────────
#+SC010:: {                          ; Win+Shift+Q — close active window
    Send("{LWin up}{RWin up}{LShift up}{RShift up}!{F4}")
}


; ── Helpers ───────────────────────────────────────────────────────

global EXCLUDED_EXES    := []
global EXCLUDED_CLASSES := ["Progman", "WorkerW", "Shell_TrayWnd",
                             "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow"]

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

    ; Exclusion list
    try {
        cls := WinGetClass("ahk_id " hwnd)
        for c in EXCLUDED_CLASSES
            if cls = c
                return false
        exe := WinGetProcessName("ahk_id " hwnd)
        for e in EXCLUDED_EXES
            if exe = e
                return false
    }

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

; Resolves the strip context for hwnd: workspace array, 1-based index, monitor,
; and monitor work area (width/height, not raw right/bottom).
; Returns false if hwnd has no workspace or is not in the strip.
_GetContext(hwnd, &ws, &wsIdx, &curMon, &monLeft, &monTop, &monW, &monH) {
    global g_workspaces
    curMon := GetWindowMonitor(hwnd)
    if !g_workspaces.Has(curMon)
        return false
    ws := g_workspaces[curMon]
    wsIdx := 0
    for idx, h in ws {
        if h = hwnd {
            wsIdx := idx
            break
        }
    }
    if wsIdx = 0
        return false
    GetMonitorWorkArea(hwnd, &mL, &mT, &mR, &mB)
    monLeft := mL
    monTop  := mT
    monW    := mR - mL
    monH    := mB - mT
    return true
}

global g_workspaces   := Map()   ; HMONITOR (Ptr) → Array of HWNDs, left-to-right
global g_windowMonitor := Map()  ; HWND (Ptr)     → HMONITOR (logical ownership)
global g_windowWidth  := Map()   ; HWND (Ptr)     → width fraction (1/3 | 1/2 | 2/3 | 1)
global g_windowSizes  := Map()   ; exe name       → width fraction (persisted across restarts)
global g_bandeaux      := Map()   ; HWND (Ptr)     → Gui (thin sidebar overlay)
global g_bandeauPics   := Map()   ; HWND (Ptr)     → GuiCtrl (Pic inside that Gui)
global g_bandeauTitles := Map()   ; HWND (Ptr)     → last title rendered (bitmap cache key)
global g_bitmaps       := Map()   ; HWND (Ptr)     → HBITMAP rendered for that bandeau
global BANDEAU_W        := 40    ; px — width of each sidebar bandeau
global BANDEAU_GAP      := 0     ; px — gap between bandeaux and focused window
global g_tileCounts       := Map()  ; HMONITOR → max visible split tiles
global TILE_COUNT_DEFAULT := 3      ; fallback tile count per monitor
global SPLIT_FRAC_DEFAULT := 0.60 ; default focused-width fraction for windows that haven't been resized
global g_viewportStart  := Map() ; HMONITOR → HWND of the leftmost visible tile
global g_hooks     := []         ; HWINEVENTHOOK handles (for cleanup on exit)
global g_hookCb    := 0          ; CallbackCreate pointer (for cleanup on exit)
global g_offscreen         := Map()   ; HWND → true when we moved it to x-32768 (skip redundant WinMove)
global g_bandeauLastRender := Map()   ; HWND → A_TickCount of last bitmap re-render
global g_monitorFocus      := Map()   ; HMONITOR → HWND last focused on that monitor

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
    ; A maximised window ignores SetWindowPos — restore it first.
    try {
        if WinGetMinMax("ahk_id " hwnd) = 1
            WinRestore("ahk_id " hwnd)
    }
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
        ; Window was off-screen (bandeau mode, moved to x-32768).
        ; Apply the target position immediately — no animation needed since there
        ; is no visible on-screen starting position to animate from.
        ; Waiting for the first _AnimTick (16 ms) causes a perceptible lag.
        if x1 < -1000 {
            static SWP := 0x4014   ; NOZORDER | NOACTIVATE | ASYNCWINDOWPOS
            DllCall("SetWindowPos", "Ptr", hwnd, "Ptr", 0,
                "Int", x2, "Int", y2, "Int", w2, "Int", h2, "UInt", SWP)
            return
        }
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
; dir ∈ { "left", "right" }
FocusDirection(dir) {
    global g_workspaces, g_windowMonitor, g_windowWidth

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    ; Edge-case guard: active window not yet registered (hook hasn't fired yet)
    if !g_windowMonitor.Has(curHwnd) {
        hMon := GetWindowMonitor(curHwnd)
        if !g_workspaces.Has(hMon)
            g_workspaces[hMon] := []
        g_workspaces[hMon].Push(curHwnd)
        g_windowMonitor[curHwnd] := hMon
    }

    ; ── Navigate ─────────────────────────────────────────────────
    if !_GetContext(curHwnd, &ws, &curIdx, &curMon, &monLeft, &monTop, &monW, &monH)
        return

    targetIdx := (dir = "left") ? curIdx - 1 : curIdx + 1

    if targetIdx < 1
        targetIdx := ws.Length
    else if targetIdx > ws.Length
        targetIdx := 1

    ; ── Activate target ──────────────────────────────────────────
    targetHwnd := ws[targetIdx]
    if WinGetMinMax("ahk_id " targetHwnd) = -1
        WinRestore("ahk_id " targetHwnd)
    WinActivate("ahk_id " targetHwnd)

    ; ── Reposition strip ─────────────────────────────────────────
    RepositionStrip(ws, targetIdx, curMon, monLeft, monTop, monW, monH)
}


; Moves keyboard focus to the nearest monitor on the left or right.
; Activates the last focused window on that monitor (falls back to first slot).
; dir ∈ { "left", "right" }
FocusMonitor(dir) {
    global g_workspaces, g_windowMonitor, g_monitorFocus

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }
    curMon := GetWindowMonitor(curHwnd)

    ; Build a list of monitors (that have windows) sorted by the relevant axis
    vertical := (dir = "up" || dir = "down")
    monitors := []
    for hMon, ws in g_workspaces {
        if ws.Length = 0
            continue
        GetMonitorWorkArea(ws[1], &mL, &mT, &mR, &mB)
        monitors.Push({ hMon: hMon, pos: vertical ? mT : mL })
    }
    if monitors.Length < 2
        return

    loop monitors.Length - 1 {
        i := A_Index
        loop monitors.Length - i {
            j := i + A_Index - 1
            if monitors[j].pos > monitors[j+1].pos {
                tmp := monitors[j], monitors[j] := monitors[j+1], monitors[j+1] := tmp
            }
        }
    }

    curIdx := 0
    for idx, m in monitors {
        if m.hMon = curMon {
            curIdx := idx
            break
        }
    }
    if curIdx = 0
        return

    targetIdx := (dir = "left" || dir = "up") ? curIdx - 1 : curIdx + 1
    if targetIdx < 1
        targetIdx := monitors.Length
    else if targetIdx > monitors.Length
        targetIdx := 1

    targetMon := monitors[targetIdx].hMon
    ws := g_workspaces[targetMon]
    if ws.Length = 0
        return

    ; Prefer the window that was last focused on that monitor
    targetHwnd := ws[1]
    if g_monitorFocus.Has(targetMon) {
        candidate := g_monitorFocus[targetMon]
        if g_windowMonitor.Has(candidate) && g_windowMonitor[candidate] = targetMon
            targetHwnd := candidate
    }

    wsIdx := 1
    for idx, h in ws {
        if h = targetHwnd {
            wsIdx := idx
            break
        }
    }

    if WinGetMinMax("ahk_id " targetHwnd) = -1
        WinRestore("ahk_id " targetHwnd)
    WinActivate("ahk_id " targetHwnd)
    GetMonitorWorkArea(targetHwnd, &mL, &mT, &mR, &mB)
    ; Move the cursor to the centre of the target monitor so new windows
    ; (Win+E, etc.) open on the right screen.
    DllCall("SetCursorPos", "Int", (mL + mR) // 2, "Int", (mT + mB) // 2)
    RepositionStrip(ws, wsIdx, targetMon, mL, mT, mR - mL, mB - mT)
}


; Sends the active window to the nearest monitor in the given direction,
; appending it to the right of that monitor's strip and keeping focus on it.
; dir ∈ { "left", "right", "up", "down" }
MoveWindowToMonitor(dir) {
    global g_workspaces, g_windowMonitor, g_monitorFocus

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    if !_GetContext(curHwnd, &ws, &curIdx, &curMon, &monLeft, &monTop, &monW, &monH)
        return

    ; Build sorted monitor list (same axis logic as FocusMonitor)
    vertical := (dir = "up" || dir = "down")
    monitors := []
    for hMon, mws in g_workspaces {
        refHwnd := (hMon = curMon) ? curHwnd : (mws.Length > 0 ? mws[1] : 0)
        if !refHwnd
            continue
        GetMonitorWorkArea(refHwnd, &mL, &mT, &mR, &mB)
        monitors.Push({ hMon: hMon, pos: vertical ? mT : mL })
    }
    if monitors.Length < 2
        return

    loop monitors.Length - 1 {
        i := A_Index
        loop monitors.Length - i {
            j := i + A_Index - 1
            if monitors[j].pos > monitors[j+1].pos {
                tmp := monitors[j], monitors[j] := monitors[j+1], monitors[j+1] := tmp
            }
        }
    }

    curMonIdx := 0
    for idx, m in monitors {
        if m.hMon = curMon {
            curMonIdx := idx
            break
        }
    }
    if curMonIdx = 0
        return

    targetMonIdx := (dir = "left" || dir = "up") ? curMonIdx - 1 : curMonIdx + 1
    if targetMonIdx < 1
        targetMonIdx := monitors.Length
    else if targetMonIdx > monitors.Length
        targetMonIdx := 1

    targetMon := monitors[targetMonIdx].hMon
    targetWs  := g_workspaces[targetMon]
    if targetWs.Length = 0
        return   ; no anchor window to query the work area

    ; Snapshot target monitor work area before touching anything
    GetMonitorWorkArea(targetWs[1], &tL, &tT, &tR, &tB)

    ; ── Transfer the window ──────────────────────────────────────────
    ws.RemoveAt(curIdx)
    g_windowMonitor[curHwnd] := targetMon
    targetWs.Push(curHwnd)
    g_monitorFocus[targetMon] := curHwnd

    ; Reposition old monitor (leave it tidy if windows remain)
    if ws.Length > 0 {
        newIdx := Min(curIdx, ws.Length)
        RepositionStrip(ws, newIdx, curMon, monLeft, monTop, monW, monH)
    }

    ; Bring the window to the target monitor and keep focus on it
    WinActivate("ahk_id " curHwnd)
    RepositionStrip(targetWs, targetWs.Length, targetMon, tL, tT, tR - tL, tB - tT)
}


; Cycles the active window's width through 1/3 → 1/2 → 2/3 → full
; and immediately repositions the strip.
; dir ∈ { "grow", "shrink" }
ResizeWindow(dir) {
    global g_workspaces, g_windowWidth, g_windowMonitor

    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }

    steps   := [1/3, 1/2, 2/3, 1.0]
    curFrac := g_windowWidth.Has(curHwnd) ? g_windowWidth[curHwnd] : 1.0

    stepIdx := 4   ; default: full (bandeau mode)
    for i, s in steps {
        if Abs(s - curFrac) < 0.01 {
            stepIdx := i
            break
        }
    }

    newStepIdx := Max(1, Min(steps.Length, stepIdx + (dir = "grow" ? 1 : -1)))

    ; Already at minimum while shrinking — minimize the window and clean up
    if dir = "shrink" && newStepIdx = stepIdx {
        if !_GetContext(curHwnd, &ws, &wsIdx, &curMon, &monLeft, &monTop, &monW, &monH)
            return
        WinMinimize("ahk_id " curHwnd)
        _HideBandeau(curHwnd)
        ws.RemoveAt(wsIdx)
        g_windowMonitor.Delete(curHwnd)
        if g_windowWidth.Has(curHwnd)
            g_windowWidth.Delete(curHwnd)
        if ws.Length = 0
            return
        newIdx := Min(wsIdx, ws.Length)
        WinActivate("ahk_id " ws[newIdx])
        RepositionStrip(ws, newIdx, curMon, monLeft, monTop, monW, monH)
        return
    }

    g_windowWidth[curHwnd] := steps[newStepIdx]

    ; Persist size keyed by exe so future windows start at the same size
    try {
        global g_windowSizes
        exe := WinGetProcessName("ahk_id " curHwnd)
        g_windowSizes[exe] := steps[newStepIdx]
        _SaveConfig()
    }

    if !_GetContext(curHwnd, &ws, &wsIdx, &curMon, &monLeft, &monTop, &monW, &monH)
        return

    RepositionStrip(ws, wsIdx, curMon, monLeft, monTop, monW, monH)
}


; Sets the number of visible split tiles and immediately repositions the strip.
SetTileCount(n) {
    global g_tileCounts, g_viewportStart
    try {
        curHwnd := WinGetID("A")
    } catch {
        return
    }
    if !_GetContext(curHwnd, &ws, &wsIdx, &curMon, &monLeft, &monTop, &monW, &monH)
        return
    g_tileCounts[curMon] := n
    if g_viewportStart.Has(curMon)
        g_viewportStart.Delete(curMon)
    RepositionStrip(ws, wsIdx, curMon, monLeft, monTop, monW, monH)
    _SaveConfig()
}


; Renders a BANDEAU_W × monH GDI bitmap with a rotated window title.
; Uses CreateFontIndirectW with lfEscapement=900 (baseline goes upward).
; Returns an HBITMAP — caller must DeleteObject when done.
_BandeauBitmap(primary, secondary, w, h, bgColorHex, textColorHex) {
    ; "RRGGBB" hex string → COLORREF (0x00BBGGRR)
    _cr(hex) {
        c := Integer("0x" hex)
        return ((c >> 16) & 0xFF) | (c & 0xFF00) | ((c & 0xFF) << 16)
    }

    ; Memory DC + colour bitmap (must use screen DC for correct colour depth)
    hdcScr  := DllCall("GetDC", "Ptr", 0, "Ptr")
    hBitmap := DllCall("CreateCompatibleBitmap", "Ptr", hdcScr, "Int", w, "Int", h, "Ptr")
    hdc     := DllCall("CreateCompatibleDC",     "Ptr", hdcScr, "Ptr")
    DllCall("ReleaseDC", "Ptr", 0, "Ptr", hdcScr)
    hOldBmp := DllCall("SelectObject", "Ptr", hdc, "Ptr", hBitmap, "Ptr")

    ; GM_ADVANCED is required for lfEscapement to take effect in MM_TEXT.
    ; In the default GM_COMPATIBLE mode the escapement angle is always forced to 0.
    DllCall("SetGraphicsMode", "Ptr", hdc, "Int", 2)  ; GM_ADVANCED = 2

    ; Background fill
    hBg := DllCall("CreateSolidBrush", "UInt", _cr(bgColorHex), "Ptr")
    rc  := Buffer(16, 0)
    NumPut("Int", 0, rc,  0), NumPut("Int", 0, rc,  4)
    NumPut("Int", w, rc,  8), NumPut("Int", h, rc, 12)
    DllCall("FillRect",    "Ptr", hdc, "Ptr", rc, "Ptr", hBg)
    DllCall("DeleteObject","Ptr", hBg)

    ; 1px border strips on left and right edges
    hBorder := DllCall("CreateSolidBrush", "UInt", _cr("2D2D45"), "Ptr")
    rcL := Buffer(16, 0)
    NumPut("Int", 0, rcL,  0), NumPut("Int", 0, rcL,  4)
    NumPut("Int", 1, rcL,  8), NumPut("Int", h, rcL, 12)
    DllCall("FillRect", "Ptr", hdc, "Ptr", rcL, "Ptr", hBorder)
    rcR := Buffer(16, 0)
    NumPut("Int", w-1, rcR, 0), NumPut("Int", 0, rcR,  4)
    NumPut("Int", w,   rcR, 8), NumPut("Int", h, rcR, 12)
    DllCall("FillRect",    "Ptr", hdc, "Ptr", rcR, "Ptr", hBorder)
    DllCall("DeleteObject","Ptr", hBorder)

    ; Helper: builds a LOGFONTW for Segoe UI rotated 90°
    _lf(sz, bold) {
        lf := Buffer(92, 0)
        NumPut("Int",   sz,           lf,  0)   ; lfHeight
        NumPut("Int",   900,          lf,  8)   ; lfEscapement
        NumPut("Int",   900,          lf, 12)   ; lfOrientation
        NumPut("Int",   bold?700:400, lf, 16)   ; lfWeight
        NumPut("UChar", 1,            lf, 23)   ; DEFAULT_CHARSET
        NumPut("UChar", 4,            lf, 24)   ; OUT_TT_PRECIS
        NumPut("UChar", 4,            lf, 26)   ; ANTIALIASED_QUALITY
        StrPut("Segoe UI", lf.Ptr + 28, 32, "UTF-16")
        return lf
    }

    DllCall("SetBkMode",    "Ptr", hdc, "Int",  1)
    DllCall("SetTextColor", "Ptr", hdc, "UInt", _cr(textColorHex))
    DllCall("SetTextAlign", "Ptr", hdc, "UInt", 0)   ; TA_LEFT

    ; Reading direction goes from high-y → low-y in the bitmap.
    ; Primary (app name) at h//2 is read first; secondary (doc) at h//4 is read after.
    hFontB := DllCall("CreateFontIndirectW", "Ptr", _lf(-16, 1), "Ptr")
    DllCall("SelectObject", "Ptr", hdc, "Ptr", hFontB, "Ptr")
    DllCall("TextOutW", "Ptr", hdc, "Int", 2, "Int", h // 2,
        "Str", primary, "Int", StrLen(primary))
    DllCall("DeleteObject", "Ptr", hFontB)

    if secondary != "" {
        hFontR := DllCall("CreateFontIndirectW", "Ptr", _lf(-12, 0), "Ptr")
        DllCall("SelectObject", "Ptr", hdc, "Ptr", hFontR, "Ptr")
        DllCall("TextOutW", "Ptr", hdc, "Int", 2, "Int", h // 4,
            "Str", secondary, "Int", StrLen(secondary))
        DllCall("DeleteObject", "Ptr", hFontR)
    }

    ; Cleanup DC (fonts are auto-deselected on DeleteDC)
    DllCall("SelectObject", "Ptr", hdc, "Ptr", hOldBmp)
    DllCall("DeleteDC",     "Ptr", hdc)

    return hBitmap
}

; Creates (or repositions) the thin sidebar GUI for a non-focused window.
; On subsequent calls the Gui is reused: the position is updated synchronously
; and the GDI bitmap is only re-rendered when the window title has changed.
_ShowBandeau(hwnd, x, monTop, monH, bgColor := "0D0D1A") {
    global g_bandeaux, g_bandeauPics, g_bandeauTitles, g_bitmaps, g_offscreen, g_bandeauLastRender, BANDEAU_W

    title := ""
    try title := WinGetTitle("ahk_id " hwnd)

    ; Move the real window off-screen — skip if already there to avoid a redundant API round-trip.
    if !g_offscreen.Has(hwnd) {
        try {
            if WinGetMinMax("ahk_id " hwnd) = 1
                WinRestore("ahk_id " hwnd)
        }
        try WinMove(x - 32768, monTop, BANDEAU_W, monH, "ahk_id " hwnd)
        g_offscreen[hwnd] := true
    }

    if g_bandeaux.Has(hwnd) {
        ; ── Reuse existing Gui ────────────────────────────────────────
        b := g_bandeaux[hwnd]

        ; Reposition synchronously — SetWindowPos without SWP_ASYNCWINDOWPOS
        ; so same-thread AHK Guis move immediately (ASYNC defers to next pump).
        ; SWP_NOACTIVATE(0x10) | SWP_NOZORDER(0x04)
        DllCall("SetWindowPos", "Ptr", b.Hwnd, "Ptr", 0,
            "Int", x, "Int", monTop, "Int", BANDEAU_W, "Int", monH, "UInt", 0x14)

        ; Re-render bitmap only when the title has changed, and at most once per 250 ms.
        if !g_bandeauTitles.Has(hwnd) || g_bandeauTitles[hwnd] != title {
            if !g_bandeauLastRender.Has(hwnd) || A_TickCount - g_bandeauLastRender[hwnd] >= 250 {
                primary   := RegExReplace(title, "^.* - ", "")
                secondary := primary != title ? SubStr(title, 1, StrLen(title) - StrLen(primary) - 3) : ""
                hBitmap   := _BandeauBitmap(primary, secondary, BANDEAU_W, monH, bgColor, "C8C8D4")
                oldBitmap := g_bitmaps.Has(hwnd) ? g_bitmaps[hwnd] : 0
                ; Update the Pic control via its Value property (AHK v2 native).
                ; If the update succeeds, swap bitmaps; on failure keep the old one.
                try {
                    g_bandeauPics[hwnd].Value := "HBITMAP:*" hBitmap
                    g_bitmaps[hwnd]        := hBitmap
                    g_bandeauTitles[hwnd]  := title
                    if oldBitmap
                        DllCall("DeleteObject", "Ptr", oldBitmap)
                } catch {
                    DllCall("DeleteObject", "Ptr", hBitmap)   ; new bitmap unused
                }
                g_bandeauLastRender[hwnd] := A_TickCount
            }
        }
        return
    }

    ; ── First time: create the Gui ────────────────────────────────────
    b := Gui("+AlwaysOnTop -Caption -Border +ToolWindow")
    b.MarginX := 0
    b.MarginY := 0

    ; Split "doc - App Name" → primary = "App Name" (bold), secondary = "doc"
    primary   := RegExReplace(title, "^.* - ", "")
    secondary := primary != title ? SubStr(title, 1, StrLen(title) - StrLen(primary) - 3) : ""

    hBitmap := _BandeauBitmap(primary, secondary, BANDEAU_W, monH, bgColor, "C8C8D4")
    ctrl    := b.Add("Pic", "x0 y0 w" BANDEAU_W " h" monH, "HBITMAP:*" hBitmap)
    g_bitmaps[hwnd]        := hBitmap
    g_bandeauTitles[hwnd]  := title

    b.Show("x" x " y" monTop " w" BANDEAU_W " h" monH " NoActivate")

    ; Hard-clip the window to its exact pixel bounds.
    ; Windows 11 DWM silently extends the non-client frame beyond the declared size,
    ; causing the rightmost bandeau to bleed onto the adjacent monitor.
    hRgn := DllCall("CreateRectRgn", "Int", 0, "Int", 0, "Int", BANDEAU_W, "Int", monH, "Ptr")
    DllCall("SetWindowRgn", "Ptr", b.Hwnd, "Ptr", hRgn, "Int", 1)

    ; Disable DWM shadow.
    DllCall("Dwmapi\DwmSetWindowAttribute",
        "Ptr", b.Hwnd, "UInt", 2, "Int*", 2, "UInt", 4)

    ; Place below taskbar in z-order.
    hTaskbar := DllCall("FindWindow", "Str", "Shell_TrayWnd", "Ptr", 0, "Ptr")
    if hTaskbar
        DllCall("SetWindowPos", "Ptr", b.Hwnd, "Ptr", hTaskbar,
            "Int", 0, "Int", 0, "Int", 0, "Int", 0, "UInt", 0x13)

    _hwnd := hwnd
    ctrl.OnEvent("Click", (*) => _BandeauActivate(_hwnd))

    g_bandeaux[hwnd]     := b
    g_bandeauPics[hwnd]  := ctrl
}

; Destroys the bandeau GUI and its GDI bitmap for a window.
_HideBandeau(hwnd) {
    global g_bandeaux, g_bandeauPics, g_bandeauTitles, g_bitmaps, g_offscreen, g_bandeauLastRender
    if g_bandeaux.Has(hwnd) {
        g_bandeaux[hwnd].Destroy()
        g_bandeaux.Delete(hwnd)
        g_bandeauPics.Delete(hwnd)
        g_bandeauTitles.Delete(hwnd)
    }
    if g_bitmaps.Has(hwnd) {
        DllCall("DeleteObject", "Ptr", g_bitmaps[hwnd])
        g_bitmaps.Delete(hwnd)
    }
    if g_offscreen.Has(hwnd)
        g_offscreen.Delete(hwnd)
    if g_bandeauLastRender.Has(hwnd)
        g_bandeauLastRender.Delete(hwnd)
}

; Called when the user clicks a bandeau — focuses the real window
; and repositions the strip around it.
_BandeauActivate(hwnd) {
    global g_workspaces
    try curMon := GetWindowMonitor(hwnd)
    catch {
        return
    }
    if !g_workspaces.Has(curMon)
        return
    ws := g_workspaces[curMon]
    wsIdx := 0
    for idx, h in ws {
        if h = hwnd {
            wsIdx := idx
            break
        }
    }
    if wsIdx = 0
        return
    if WinGetMinMax("ahk_id " hwnd) = -1
        WinRestore("ahk_id " hwnd)
    WinActivate("ahk_id " hwnd)
    GetMonitorWorkArea(hwnd, &monLeft, &monTop, &monRight, &monBottom)
    RepositionStrip(ws, wsIdx, curMon, monLeft, monTop, monRight - monLeft, monBottom - monTop)
}


; Lays out the strip in one of two modes depending on the focused window's fraction:
;   • fraction = 1.0 (default) — bandeau mode:
;       focused window fills monW minus one BANDEAU_W slot per other window;
;       non-focused windows become thin labeled sidebars.
;   • fraction < 1.0 — split mode:
;       focused gets its fraction, others share the rest equally (no bandeaux).
RepositionStrip(ws, targetIdx, curMon, monLeft, monTop, monW, monH) {
    global g_windowWidth, g_viewportStart, g_anims, BANDEAU_W, BANDEAU_GAP, SPLIT_FRAC_DEFAULT, g_tileCounts, TILE_COUNT_DEFAULT

    n := ws.Length
    if n = 0
        return

    _HideBandeau(ws[targetIdx])

    if n = 1 {
        _AnimStart(ws[1], monLeft, monTop, monW, monH)
        return
    }

    focusFrac := g_windowWidth.Has(ws[targetIdx]) ? g_windowWidth[ws[targetIdx]] : SPLIT_FRAC_DEFAULT

    if focusFrac >= 1.0 {
        ; ── Bandeau mode ──────────────────────────────────────────
        ; Each bandeau slot = BANDEAU_W + BANDEAU_GAP; gap sits to the right,
        ; creating separation between all adjacent elements.
        step   := BANDEAU_W + BANDEAU_GAP
        nLeft  := targetIdx - 1
        nRight := n - targetIdx
        focusX := monLeft + nLeft * step
        focusW := monW - (nLeft + nRight) * step

        _AnimStart(ws[targetIdx], focusX, monTop, focusW, monH)

        colors := ["0D0D1A", "181828"]
        x := monLeft
        loop nLeft {
            _ShowBandeau(ws[A_Index], x, monTop, monH, colors[Mod(A_Index, 2) + 1])
            x += step
        }
        x := focusX + focusW + BANDEAU_GAP
        loop nRight {
            _ShowBandeau(ws[targetIdx + A_Index], x, monTop, monH, colors[Mod(A_Index, 2) + 1])
            x += step
        }
    } else {
        ; ── Split mode ────────────────────────────────────────────
        ; Up to TILE_COUNT_DEFAULT (or per-monitor override) consecutive windows
        ; are shown as real tiles. The viewport is sticky: it only shifts when
        ; the focused window falls outside the currently visible range.
        step     := BANDEAU_W + BANDEAU_GAP
        nVisible := Min(n, g_tileCounts.Has(curMon) ? g_tileCounts[curMon] : TILE_COUNT_DEFAULT)

        ; Restore viewport from last known state (HWND-keyed, robust to pruning).
        tileL := 0
        if g_viewportStart.Has(curMon) {
            for i, h in ws {
                if h = g_viewportStart[curMon] {
                    tileL := i
                    break
                }
            }
        }
        if tileL = 0   ; viewport not set or its anchor window was pruned
            tileL := Max(1, targetIdx - (nVisible - 1) // 2)

        tileL := Max(1, Min(n - nVisible + 1, tileL))
        tileR := Min(n, tileL + nVisible - 1)

        ; If targetIdx is outside the current viewport, shift minimally to include it.
        if targetIdx < tileL
            tileL := targetIdx
        else if targetIdx > tileR
            tileL := targetIdx - nVisible + 1
        tileL := Max(1, Min(n - nVisible + 1, tileL))
        tileR := Min(n, tileL + nVisible - 1)
        tileL := Max(1, tileR - nVisible + 1)   ; final re-clamp

        g_viewportStart[curMon] := ws[tileL]   ; persist the new viewport start

        nTiles  := tileR - tileL + 1
        nBLeft  := tileL - 1
        nBRight := n - tileR

        ; Tile area — same positioning formula as bandeau mode
        tileAreaX := monLeft + nBLeft * step
        tileAreaW := monW - (nBLeft + nBRight) * step

        ; Focused window gets its stored fraction; non-focused tiles share the rest equally.
        ; Every focus change triggers a full resize so each window returns to its size on focus.
        focusW := Round(focusFrac * tileAreaW)
        focusW := Max(1, Min(tileAreaW - (nTiles - 1), focusW))
        otherW := nTiles > 1 ? (tileAreaW - focusW) // (nTiles - 1) : 0

        colors := ["0D0D1A", "181828"]

        ; Left bandeaux
        x := monLeft
        loop nBLeft {
            _ShowBandeau(ws[A_Index], x, monTop, monH, colors[Mod(A_Index, 2) + 1])
            x += step
        }

        ; Visible tiles — synchronous SetWindowPos so DWM updates this frame
        static SWP_TILE := 0x0014   ; NOZORDER | NOACTIVATE (no ASYNCWINDOWPOS)
        x := tileAreaX
        loop nTiles {
            i    := tileL + A_Index - 1
            hwnd := ws[i]
            _HideBandeau(hwnd)
            w := (A_Index = nTiles) ? tileAreaX + tileAreaW - x
               : (i = targetIdx)    ? focusW
               :                      otherW
            if g_anims.Has(hwnd)   ; cancel any in-flight animation
                g_anims.Delete(hwnd)
            DllCall("SetWindowPos", "Ptr", hwnd, "Ptr", 0,
                "Int", x, "Int", monTop, "Int", w, "Int", monH, "UInt", SWP_TILE)
            x += w
        }

        ; Right bandeaux
        x := tileAreaX + tileAreaW + BANDEAU_GAP
        loop nBRight {
            _ShowBandeau(ws[tileR + A_Index], x, monTop, monH, colors[Mod(A_Index, 2) + 1])
            x += step
        }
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

    if !_GetContext(curHwnd, &ws, &curIdx, &curMon, &monLeft, &monTop, &monW, &monH)
        return

    swapIdx := (dir = "left") ? curIdx - 1 : curIdx + 1
    if swapIdx < 1 || swapIdx > ws.Length
        return

    tmp           := ws[curIdx]
    ws[curIdx]    := ws[swapIdx]
    ws[swapIdx]   := tmp
    g_workspaces[curMon] := ws

    ; curHwnd has moved to swapIdx — reposition with it still as focus
    RepositionStrip(ws, swapIdx, curMon, monLeft, monTop, monW, monH)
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

; ── WinEventHook — reactive window lifecycle tracking ──────────────────────────

; Registers hooks so FocusDirection no longer needs WinGetList discovery.
_SetupEventHooks() {
    global g_hooks, g_hookCb
    g_hookCb := CallbackCreate(_WinEventProc,, 7)
    pCb   := g_hookCb
    flags := 0x0002   ; WINEVENT_SKIPOWNPROCESS
    ; EVENT_SYSTEM_FOREGROUND (0x0003) — window gained foreground → discover
    g_hooks.Push(DllCall("SetWinEventHook",
        "UInt", 0x0003, "UInt", 0x0003, "Ptr", 0, "Ptr", pCb,
        "UInt", 0, "UInt", 0, "UInt", flags, "Ptr"))
    ; EVENT_OBJECT_DESTROY (0x8001) — window destroyed → prune
    g_hooks.Push(DllCall("SetWinEventHook",
        "UInt", 0x8001, "UInt", 0x8001, "Ptr", 0, "Ptr", pCb,
        "UInt", 0, "UInt", 0, "UInt", flags, "Ptr"))
    ; EVENT_SYSTEM_MINIMIZESTART/END (0x0016–0x0017) — minimize ↔ restore
    g_hooks.Push(DllCall("SetWinEventHook",
        "UInt", 0x0016, "UInt", 0x0017, "Ptr", 0, "Ptr", pCb,
        "UInt", 0, "UInt", 0, "UInt", flags, "Ptr"))
    ; EVENT_SYSTEM_MOVESIZEEND (0x000B) — detect monitor changes after drag
    g_hooks.Push(DllCall("SetWinEventHook",
        "UInt", 0x000B, "UInt", 0x000B, "Ptr", 0, "Ptr", pCb,
        "UInt", 0, "UInt", 0, "UInt", flags, "Ptr"))
}

_WinEventProc(hHook, event, hwnd, idObject, idChild, idEventThread, dwmsEventTime) {
    if !hwnd
        return
    if event = 0x0003                       ; EVENT_SYSTEM_FOREGROUND
        _OnWindowForeground(hwnd)
    else if event = 0x8001 && idObject = 0  ; EVENT_OBJECT_DESTROY (window itself)
        _OnWindowDestroyed(hwnd)
    else if event = 0x0016                  ; EVENT_SYSTEM_MINIMIZESTART
        _OnWindowDestroyed(hwnd)
    else if event = 0x0017                  ; EVENT_SYSTEM_MINIMIZEEND
        _OnWindowForeground(hwnd)
    else if event = 0x000B                  ; EVENT_SYSTEM_MOVESIZEEND
        _OnWindowMoved(hwnd)
}

; Called when a window gains foreground: add to strip if not yet tracked,
; and always update the per-monitor last-focused tracker.
_OnWindowForeground(hwnd) {
    global g_workspaces, g_windowMonitor, g_monitorFocus, g_windowWidth, g_windowSizes
    if !g_windowMonitor.Has(hwnd) {
        try {
            if !IsValidTarget(hwnd) {
                ; Title may still be empty while the app is initialising.
                ; Schedule one retry so we catch it once it's ready.
                if WinGetTitle("ahk_id " hwnd) = ""
                    SetTimer(() => _RetryForeground(hwnd), -500)
                return
            }
            hMon := GetWindowMonitor(hwnd)
        } catch {
            return
        }
        if !g_workspaces.Has(hMon)
            g_workspaces[hMon] := []
        ws := g_workspaces[hMon]
        insertIdx := ws.Length + 1
        if g_monitorFocus.Has(hMon) {
            focused := g_monitorFocus[hMon]
            for idx, h in ws {
                if h = focused {
                    insertIdx := idx + 1
                    break
                }
            }
        }
        ws.InsertAt(insertIdx, hwnd)
        g_windowMonitor[hwnd] := hMon
        ; Restore saved size for this exe
        try {
            exe := WinGetProcessName("ahk_id " hwnd)
            if g_windowSizes.Has(exe)
                g_windowWidth[hwnd] := g_windowSizes[exe]
        }
    }
    g_monitorFocus[g_windowMonitor[hwnd]] := hwnd
}

; One-shot retry for windows that had an empty title on first foreground event.
; Adds to the strip and repositions only if the window is still in the foreground.
_RetryForeground(hwnd) {
    global g_windowMonitor
    if g_windowMonitor.Has(hwnd)   ; already picked up by another event
        return
    _OnWindowForeground(hwnd)
    try {
        if WinGetID("A") = hwnd {
            if _GetContext(hwnd, &ws, &wsIdx, &curMon, &mL, &mT, &mW, &mH)
                RepositionStrip(ws, wsIdx, curMon, mL, mT, mW, mH)
        }
    }
}

; Called when a window is destroyed or minimized: remove from strip and reposition.
_OnWindowDestroyed(hwnd) {
    global g_workspaces, g_windowMonitor, g_windowWidth
    if !g_windowMonitor.Has(hwnd)
        return
    hMon := g_windowMonitor[hwnd]
    g_windowMonitor.Delete(hwnd)
    if g_windowWidth.Has(hwnd)
        g_windowWidth.Delete(hwnd)
    _HideBandeau(hwnd)
    removedIdx := 0
    if g_workspaces.Has(hMon) {
        ws := g_workspaces[hMon]
        for idx, h in ws {
            if h = hwnd {
                removedIdx := idx
                ws.RemoveAt(idx)
                break
            }
        }
    }
    if !g_workspaces.Has(hMon) || g_workspaces[hMon].Length = 0
        return
    ws := g_workspaces[hMon]
    ; Default: slide focus to the slot the closed window occupied (clamped)
    focusIdx := removedIdx > 0 ? Min(removedIdx, ws.Length) : 1
    ; Prefer the window currently in the foreground if it lives on the same monitor
    try {
        activeHwnd := WinGetID("A")
        for idx, h in ws {
            if h = activeHwnd {
                focusIdx := idx
                break
            }
        }
    }
    GetMonitorWorkArea(ws[focusIdx], &mL, &mT, &mR, &mB)
    RepositionStrip(ws, focusIdx, hMon, mL, mT, mR - mL, mB - mT)
}

; Called after the user finishes a move/resize: detects monitor changes.
_OnWindowMoved(hwnd) {
    global g_workspaces, g_windowMonitor
    if !g_windowMonitor.Has(hwnd)
        return
    oldMon := g_windowMonitor[hwnd]
    try
        newMon := GetWindowMonitor(hwnd)
    catch
        return
    if newMon = oldMon
        return
    ; Remove from old monitor's workspace
    if g_workspaces.Has(oldMon) {
        ws := g_workspaces[oldMon]
        for idx, h in ws {
            if h = hwnd {
                ws.RemoveAt(idx)
                break
            }
        }
    }
    ; Register on new monitor
    g_windowMonitor[hwnd] := newMon
    if !g_workspaces.Has(newMon)
        g_workspaces[newMon] := []
    g_workspaces[newMon].Push(hwnd)
    ; Reposition old monitor (if it still has windows)
    if g_workspaces.Has(oldMon) && g_workspaces[oldMon].Length > 0 {
        ws := g_workspaces[oldMon]
        try
            activeHwnd := WinGetID("A")
        catch
            activeHwnd := 0
        focusIdx := 1
        for idx, h in ws {
            if h = activeHwnd {
                focusIdx := idx
                break
            }
        }
        GetMonitorWorkArea(ws[focusIdx], &mL, &mT, &mR, &mB)
        RepositionStrip(ws, focusIdx, oldMon, mL, mT, mR - mL, mB - mT)
    }
    ; Reposition new monitor around the moved window
    ws := g_workspaces[newMon]
    wsIdx := ws.Length   ; moved window is at the end
    GetMonitorWorkArea(hwnd, &mL, &mT, &mR, &mB)
    RepositionStrip(ws, wsIdx, newMon, mL, mT, mR - mL, mB - mT)
}

_CleanupHooks(*) {
    global g_hooks, g_hookCb
    for h in g_hooks
        DllCall("UnhookWinEvent", "Ptr", h)
    if g_hookCb
        CallbackFree(g_hookCb)
}

; ── TOML config ────────────────────────────────────────────────────────────────

; Returns the "left,top" work-area origin for a HMONITOR — stable config key.
_MonitorKey(hMon) {
    info := Buffer(40, 0)
    NumPut("UInt", 40, info, 0)
    DllCall("GetMonitorInfo", "Ptr", hMon, "Ptr", info)
    return NumGet(info, 20, "Int") "," NumGet(info, 24, "Int")
}

; Parses a minimal subset of TOML (sections, scalars, string arrays, quoted keys).
; Returns Map{ sectionName → Map{ key → value } }
_TomlRead(path) {
    result  := Map()
    section := ""
    try {
        f := FileOpen(path, "r", "UTF-8")
    } catch {
        return result
    }
    while !f.AtEOF {
        line := Trim(f.ReadLine(), " `t`r`n")
        ; Strip trailing inline comment (space + #)
        if (p := InStr(line, " #")) > 0
            line := Trim(SubStr(line, 1, p - 1))
        if SubStr(line, 1, 1) = "#" || line = ""
            continue
        ; Section header
        if RegExMatch(line, "^\[(.+)\]$", &m) {
            section := Trim(m[1], " `t")
            if !result.Has(section)
                result[section] := Map()
            continue
        }
        if section = ""
            continue
        p := InStr(line, "=")
        if !p
            continue
        key := Trim(SubStr(line, 1, p - 1), " `t`"'")
        val := Trim(SubStr(line, p + 1),    " `t")
        ; Parse value
        if val = "[]"
            result[section][key] := []
        else if SubStr(val, 1, 1) = "[" {
            arr   := []
            inner := SubStr(val, 2, StrLen(val) - 2)
            for item in StrSplit(inner, ",") {
                item := Trim(item, " `t`"'")
                if item != ""
                    arr.Push(item)
            }
            result[section][key] := arr
        } else if SubStr(val, 1, 1) = "`"" || SubStr(val, 1, 1) = "'" {
            result[section][key] := Trim(val, "`"'")
        } else if InStr(val, ".") {
            try {
                result[section][key] := Float(val)
            } catch {
                result[section][key] := val
            }
        } else {
            try {
                result[section][key] := Integer(val)
            } catch {
                result[section][key] := val
            }
        }
    }
    f.Close()
    return result
}

; Formats a single AHK value as a TOML literal.
_TomlFmtVal(v) {
    if v is Array {
        out := "["
        for i, item in v {
            if i > 1
                out .= ", "
            out .= '`"' item '`"'
        }
        return out "]"
    }
    if v is Float
        return Format("{:.2f}", v)
    if v is Integer
        return v
    return '`"' v '`"'
}

; Writes Map{ section → Map{ key → value } } to a TOML file.
_TomlWrite(path, data) {
    out := ""
    for section, entries in data {
        out .= "[" section "]`n"
        for key, val in entries {
            k   := InStr(key, ",") ? '`"' key '`"' : key
            out .= k " = " _TomlFmtVal(val) "`n"
        }
        out .= "`n"
    }
    try FileDelete(path)
    f := FileOpen(path, "w", "UTF-8")
    f.Write(out)
    f.Close()
}

; Loads config from hyprlent.toml.
; pass = "scalars"     → reads [config] and initialises globals
; pass = "tile_counts" → reads [tile_counts] and populates g_tileCounts (needs g_workspaces)
_LoadConfig(pass) {
    global TILE_COUNT_DEFAULT, BANDEAU_W, ANIM_DUR, BORDER_ACTIVE, SPLIT_FRAC_DEFAULT
    global EXCLUDED_EXES, EXCLUDED_CLASSES, g_tileCounts, g_workspaces
    static cfgPath := A_ScriptDir "\hyprlent.toml"

    data := _TomlRead(cfgPath)

    if pass = "scalars" && !FileExist(cfgPath)
        _SaveConfig()   ; write defaults on first run

    if pass = "scalars" {
        if data.Has("config") {
            cfg := data["config"]
            if cfg.Has("tile_count_default")
                TILE_COUNT_DEFAULT := cfg["tile_count_default"]
            if cfg.Has("bandeau_width")
                BANDEAU_W := cfg["bandeau_width"]
            if cfg.Has("anim_duration")
                ANIM_DUR := cfg["anim_duration"]
            if cfg.Has("border_color_active")
                BORDER_ACTIVE := Integer("0x" . cfg["border_color_active"])
            if cfg.Has("split_frac_default")
                SPLIT_FRAC_DEFAULT := cfg["split_frac_default"]
            if cfg.Has("excluded_exes")
                EXCLUDED_EXES := cfg["excluded_exes"]
            if cfg.Has("excluded_classes")
                EXCLUDED_CLASSES := cfg["excluded_classes"]
        }
        if data.Has("window_sizes") {
            for exe, frac in data["window_sizes"]
                g_windowSizes[exe] := frac
        }
        return
    }

    if pass = "tile_counts" {
        if data.Has("tile_counts") {
            tc := data["tile_counts"]
            for hMon, ws in g_workspaces {
                k := _MonitorKey(hMon)
                if tc.Has(k)
                    g_tileCounts[hMon] := tc[k]
            }
        }
    }
}

; Persists current config globals and per-monitor tile counts to hyprlent.toml.
_SaveConfig() {
    global TILE_COUNT_DEFAULT, BANDEAU_W, ANIM_DUR, BORDER_ACTIVE, SPLIT_FRAC_DEFAULT
    global EXCLUDED_EXES, EXCLUDED_CLASSES, g_tileCounts, g_workspaces, g_windowSizes
    static cfgPath := A_ScriptDir "\hyprlent.toml"

    cfg := Map(
        "tile_count_default", TILE_COUNT_DEFAULT,
        "bandeau_width",      BANDEAU_W,
        "anim_duration",      ANIM_DUR,
        "border_color_active", Format("{:08X}", BORDER_ACTIVE),
        "split_frac_default", SPLIT_FRAC_DEFAULT,
        "excluded_exes",      EXCLUDED_EXES,
        "excluded_classes",   EXCLUDED_CLASSES
    )

    tc := Map()
    for hMon, n in g_tileCounts
        tc[_MonitorKey(hMon)] := n

    ws := Map()
    for exe, frac in g_windowSizes
        ws[exe] := frac

    _TomlWrite(cfgPath, Map("config", cfg, "tile_counts", tc, "window_sizes", ws))
}

; ── Initial window discovery ───────────────────────────────────────
; Enumerate all valid windows, group them by monitor (sorted left→right),
; register ownership, then lay out each monitor's strip immediately.
_InitWorkspaces() {
    global g_workspaces, g_windowMonitor

    ; Collect windows per monitor
    monWins := Map()
    for hwnd in WinGetList() {
        try {
            if !IsValidTarget(hwnd)
                continue
            WinGetPos(&wx, &wy, &ww, &wh, "ahk_id " hwnd)
            hMon := GetWindowMonitor(hwnd)
        } catch {
            continue
        }
        if !monWins.Has(hMon)
            monWins[hMon] := []
        monWins[hMon].Push({hwnd: hwnd, midX: wx + ww / 2})
    }

    ; Sort each monitor's windows by centre X and register ownership
    for hMon, wins in monWins {
        loop wins.Length - 1 {
            i := A_Index
            loop wins.Length - i {
                j := i + A_Index - 1
                if wins[j].midX > wins[j+1].midX {
                    tmp := wins[j], wins[j] := wins[j+1], wins[j+1] := tmp
                }
            }
        }
        ws := []
        for entry in wins {
            ws.Push(entry.hwnd)
            g_windowMonitor[entry.hwnd] := hMon
        }
        g_workspaces[hMon] := ws
    }

    ; Reposition each monitor around its active (or first) window
    activeHwnd := 0
    try activeHwnd := WinGetID("A")

    for hMon, ws in g_workspaces {
        if ws.Length = 0
            continue
        targetIdx := 1
        for idx, hwnd in ws {
            if hwnd = activeHwnd {
                targetIdx := idx
                break
            }
        }
        GetMonitorWorkArea(ws[1], &mL, &mT, &mR, &mB)
        RepositionStrip(ws, targetIdx, hMon, mL, mT, mR - mL, mB - mT)
    }
}

_LoadConfig("scalars")
_InitWorkspaces()
_LoadConfig("tile_counts")
_SetupEventHooks()
OnExit(_CleanupHooks)
