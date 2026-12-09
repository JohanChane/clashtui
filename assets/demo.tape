Output assets/frames/

Set Padding 40
Set FontSize 44
Set Width 3840
Set Height 2160
Set Framerate 30
Set FontFamily "Maple Mono NF CN"
Set Theme "Catppuccin Mocha"
Set Shell zsh

# ── 1 Status: Launch ClashTui ────────────────────────────────────
Sleep 500ms
Type "clashtui"
Enter
Sleep 2s

# ── 2 File: Shortcut help, generate template, update & apply ─────
Type "2"
Sleep 1s
Type "?"
Sleep 1.5s
Escape
Sleep 500ms
Type "l"
Sleep 500ms
Enter
Sleep 1s
Type "h"
Sleep 500ms
Type "j"
Sleep 500ms
Type "u"
Sleep 3.5s
Enter
Sleep 500ms
Enter
# Pre-authenticated sudo session (sudo -v); enter password here only if prompted
Sleep 3s

# ── 3 Proxies: Expand group, jump to subgroup, test delay, select ─
Type "3"
Sleep 1s
Type "l"
Sleep 500ms
Type "jjjj"
Sleep 500ms
Type "ll"
Sleep 500ms
Type "t"
Sleep 10s
Type "jjjjjjjjjjjjjjjjjjj"
Sleep 500ms
Enter
Sleep 1.5s

# ── 4 Connections: Shortcut help, bottom/top, fuzzy find ─────────
Type "4"
Sleep 2s
Type "?"
Sleep 2s
Escape
Sleep 500ms
Type "G"
Sleep 1s
Type "gg"
Sleep 1s
Type "f"
Sleep 500ms
Type "443"
Sleep 2s
Enter
Sleep 1.5s

# ── 5 Logs: Resume capture, filter by :443, pause capture ────────
Type "5"
Sleep 1s
Type "p"
Sleep 2.5s
Type "/"
Sleep 500ms
Type ":443"
Enter
Sleep 2s
Type "p"
Sleep 1s

# ── 6 Settings: Open Mode selector ───────────────────────────────
Type "6"
Sleep 1s
Enter
Sleep 1.5s
Escape
Sleep 1s

# ── 7 CoreSrvCtl: Stop, start, and switch core to mihomo ─────────
Type "7"
Sleep 1s
Type "j"
Sleep 500ms
Enter
Sleep 3s
Type "k"
Sleep 500ms
Enter
Sleep 4s
Type "jjjj"
Sleep 500ms
Enter
Sleep 3s
Enter
Sleep 1s

# ── Relaunch ClashTui in mihomo mode & start mihomo ──────────────
Type "clashtui"
Enter
Sleep 2s
Type "7"
Sleep 1s
Enter
Sleep 4s

# ── Tour mihomo tabs with numeric keys ───────────────────────────
Type "1"
Sleep 1.5s
Type "2"
Sleep 1.5s
Type "3"
Sleep 1.5s
Type "6"
Sleep 2s
