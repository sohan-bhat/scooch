line
line "### The menu bar icon"
window_pid() { pgrep -f "/Contents/MacOS/scooch-app" | head -1; }
window_count() { pgrep -f "/Contents/MacOS/scooch-app" | wc -l | tr -d ' '; }
app_alive() { [ -n "$(window_pid)" ]; }
app_gone() { [ -z "$(window_pid)" ]; }
daemon_pid() { pgrep -f "MacOS/scooch watch" | head -1; }
daemon_count() { pgrep -f "MacOS/scooch watch" | wc -l | tr -d ' '; }
daemon_alive() { [ -n "$(daemon_pid)" ]; }
daemon_gone() { [ -z "$(daemon_pid)" ]; }
window_gone() { [ -z "$(window_id)" ]; }
scooch_list() { ps -axo pid=,args= | awk '{ n = $2; sub(/.*\//, "", n); if (n == "scooch" || n == "scooch-app") { $1 = $1; print } }'; }
scooch_count() { scooch_list | awk 'END { print NR }'; }
scooch_listed() { scooch_list | cut -c1-160 | tr '\n' ';'; }
one_process() { [ "$(scooch_count)" = 1 ] && [ "$(scooch_list | awk '{ print $1 }')" = "$(daemon_pid)" ]; }
no_scooch() { [ "$(scooch_count)" = 0 ]; }
dock_item() { limited 15 osascript -e 'tell application "System Events" to tell process "Dock"' -e 'set told to "items"' -e 'repeat with item_ in (every UI element of list 1)' -e 'if name of item_ is "Scooch" then set told to told & " running " & (value of attribute "AXIsApplicationRunning" of item_ as text)' -e 'end repeat' -e 'return told' -e 'end tell' 2>/dev/null; }
in_dock() { grep -q 'running true' <<<"$(dock_item)"; }
not_in_dock() { ! in_dock; }
kind() { lsappinfo info -only ApplicationType -app me.sohanbhat.scooch.window 2>/dev/null | sed 's/.*=//' | tr -d '"'; }
daemon_kind() { lsappinfo info -only ApplicationType -app me.sohanbhat.scooch 2>/dev/null | sed 's/.*=//' | tr -d '"'; }

layer_windows() {
  [ -n "${1:-}" ] || { echo 0; return; }
  limited 15 osascript -l JavaScript -e '
    function run(argv) {
      ObjC.import("CoreGraphics");
      const wanted = Number(argv[0]);
      const list = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionAll, 0))) || [];
      return String(list.filter((w) => w.kCGWindowOwnerPID === wanted && w.kCGWindowLayer === 25).length);
    }' "$1" 2>/dev/null || echo 0
}
icon_windows() { layer_windows "$(daemon_pid)"; }
icon_shown() { [ "$(icon_windows)" -ge 1 ] 2>/dev/null; }
icon_gone() { ! icon_shown; }
app_icon() { [ "$(layer_windows "$(window_pid)")" -ge 1 ] 2>/dev/null; }

status() {
  limited 60 osascript - "$(daemon_pid)" "$@" <<'APPLESCRIPT' 2>&1
on run argv
  set wanted to item 1 of argv
  set what to item 2 of argv
  if wanted is "" then return "no daemon runs"
  tell application "System Events"
    set found to every process whose unix id is (wanted as integer)
    if (count of found) is 0 then return "no process " & wanted
    set daemonApp to item 1 of found
    set bars to menu bars of daemonApp
    if (count of bars) is 0 then return "no menu bar"
    set icon to missing value
    repeat with b from 1 to count of bars
      set bar to item b of bars
      repeat with n from 1 to count of menu bar items of bar
        set entry to menu bar item n of bar
        set extra to ""
        try
          set extra to (value of attribute "AXSubrole" of entry) as text
        end try
        if extra is "AXMenuExtra" then
          set icon to entry
          exit repeat
        end if
      end repeat
      if icon is not missing value then exit repeat
    end repeat
    if icon is missing value then
      set bar to item -1 of bars
      if (count of menu bar items of bar) is 0 then return "no status item in " & (count of bars) & " menu bars"
      set icon to menu bar item 1 of bar
      set called to ""
      try
        set called to (name of icon) as text
      end try
      if called is "Apple" then return "no status item in " & (count of bars) & " menu bars"
    end if
    if what is "where" then
      set {x, y} to position of icon
      set {w, h} to size of icon
      return "at " & x & " " & y & " size " & w & " " & h & " of " & (count of bars) & " menu bars"
    end if
    if what is "ax" then
      click icon
      delay 1
      return "pressed the icon through accessibility"
    end if
    if what is "open" then
      return (exists menu 1 of icon) as text
    end if
    if what is "items" then
      set told to {}
      repeat with entry in (menu items of menu 1 of icon)
        set label to "separator"
        try
          set label to (name of entry) as text
        end try
        if label is "missing value" then set label to "separator"
        set mark to ""
        try
          set mark to (value of attribute "AXMenuItemMarkChar" of entry) as text
        end try
        if mark is "missing value" then set mark to ""
        set shown to "on"
        try
          if not (enabled of entry) then set shown to "dim"
        end try
        set end of told to label & " " & shown & " " & mark
      end repeat
      set AppleScript's text item delimiters to "|"
      return told as text
    end if
    if what is "press" then
      click menu item (item 3 of argv) of menu 1 of icon
      return "pressed " & (item 3 of argv)
    end if
    if what is "close" then
      key code 53
      return "closed the menu"
    end if
  end tell
end run
APPLESCRIPT
}

mouse_at() {
  limited 15 osascript -l JavaScript -e "
    ObjC.import('CoreGraphics');
    const spot = \$.CGPointMake($1, $2);
    for (const kind of [\$.kCGEventLeftMouseDown, \$.kCGEventLeftMouseUp]) {
      \$.CGEventPost(\$.kCGHIDEventTap, \$.CGEventCreateMouseEvent(null, kind, spot, \$.kCGMouseButtonLeft));
      delay(0.08);
    }
    'clicked';" 2>&1
}

menu_open() { [ "$(status open)" = true ]; }
reachable() { grep -q '^at ' <<<"$(status where)"; }
front() { limited 15 osascript -e 'tell application "System Events" to get bundle identifier of first process whose frontmost is true' 2>/dev/null; }
to_front() { limited 15 osascript -e 'tell application "System Events" to set frontmost of (first process whose bundle identifier is "me.sohanbhat.scooch.window") to true' >/dev/null 2>&1; sleep 1; }
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

mouse_move() {
  limited 15 osascript -l JavaScript -e "ObjC.import('CoreGraphics'); \$.CGEventPost(\$.kCGHIDEventTap, \$.CGEventCreateMouseEvent(null, \$.kCGEventMouseMoved, \$.CGPointMake($1, $2), \$.kCGMouseButtonLeft)); 'moved';" >/dev/null 2>&1
}

open_menu() {
  local where x y w h
  status ax >/dev/null
  if wait_for 3 menu_open >/dev/null; then echo "the menu opened through accessibility"; return 0; fi
  where=$(status where)
  read -r x y w h <<<"$(sed -n 's/^at \([0-9-]*\) \([0-9-]*\) size \([0-9]*\) \([0-9]*\).*/\1 \2 \3 \4/p' <<<"$where")"
  if [ -z "${x:-}" ]; then echo "no icon to press, $where"; return 1; fi
  mouse_at "$((x + w / 2))" "$((y + h / 2))" >/dev/null
  if wait_for 5 menu_open >/dev/null; then echo "a press of the icon opened the menu, accessibility alone did not"; return 0; fi
  echo "the menu did not open, $where"
  return 1
}

press_item() {
  local how
  how=$(open_menu)
  line "- $how"
  line "- the menu reads $(status items)"
  line "- $(status press "$1")"
  sleep 2
}

checked_on() { status items | tr '|' '\n' | grep -q '^On on ✓'; }
reads_menu() {
  local told
  told=$(status items)
  [ "$(cut -d'|' -f1 <<<"$told")" = "Open Scooch on " ] && grep -q '^On on' <<<"$(cut -d'|' -f2 <<<"$told")" && [ "$(cut -d'|' -f4 <<<"$told")" = "Quit Scooch on " ]
}

rusage() {
  python3 - "$1" <<'PY'
import ctypes, sys
class Usage(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(name, ctypes.c_uint64) for name in ("user", "system", "idle", "interrupt", "pageins", "wired", "resident", "footprint", "start", "exit", "cu", "cs", "ci", "cint", "cp", "ce", "read", "written")]
class Base(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]
system = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
usage, base = Usage(), Base()
system.mach_timebase_info(ctypes.byref(base))
if system.proc_pid_rusage(int(sys.argv[1]), 2, ctypes.byref(usage)) != 0:
    sys.exit(1)
cpu = (usage.user + usage.system) * base.numer / base.denom / 1e6
print(usage.idle, usage.interrupt, usage.footprint, usage.resident, round(cpu, 1))
PY
}

quiet_minutes() {
  local pid before after first counts="" least="" woke idle0 idle1 cpu0 cpu1 foot1 res1
  mouse_move 300 300
  sleep 3
  pid=$(daemon_pid)
  first=$(rusage "$pid")
  before=$first
  for minute in 1 2 3 4 5; do
    sleep 60
    after=$(rusage "$pid")
    read -r idle0 _ _ _ _ <<<"${before:-0 0 0 0 0}"
    read -r idle1 _ _ _ _ <<<"${after:-0 0 0 0 0}"
    woke=$((idle1 - idle0))
    counts="$counts $woke"
    if [ -z "$least" ] || [ "$woke" -lt "$least" ]; then least=$woke; fi
    before=$after
  done
  read -r _ _ _ _ cpu0 <<<"${first:-0 0 0 0 0}"
  read -r _ _ foot1 res1 cpu1 <<<"${after:-0 0 0 0 0}"
  quiet_least=$least
  if [ -z "$first" ] || [ -z "$after" ]; then quiet_least=unread; line "- the usage of the daemon $pid could not be read"; fi
  line "- over five quiet minutes, $1, the daemon $pid woke from idle$counts times, one count a minute, used $(awk -v a="$cpu0" -v b="$cpu1" 'BEGIN { printf "%.1f", b - a }') ms of CPU in all, and holds a footprint of $(awk -v f="$foot1" 'BEGIN { printf "%.1f", f / 1048576 }') MB with $(awk -v r="$res1" 'BEGIN { printf "%.1f", r / 1048576 }') MB resident"
}

quiet_minute() {
  local pid before after
  mouse_move 300 300
  sleep 3
  pid=$(daemon_pid)
  before=$(rusage "$pid")
  sleep 60
  after=$(rusage "$pid")
  read -r idle0 int0 _ _ cpu0 <<<"${before:-0 0 0 0 0}"
  read -r idle1 int1 foot1 res1 cpu1 <<<"${after:-0 0 0 0 0}"
  quiet_idle=$((idle1 - idle0))
  quiet_int=$((int1 - int0))
  quiet_read=no
  if [ -n "$before" ] && [ -n "$after" ]; then quiet_read=yes; else line "- the usage of the daemon $pid could not be read"; fi
  line "- over a quiet minute, $1, the daemon $pid woke $quiet_idle times from idle and $quiet_int times by interrupt, used $(awk -v a="$cpu0" -v b="$cpu1" 'BEGIN { printf "%.1f", b - a }') ms of CPU, and holds a footprint of $(awk -v f="$foot1" 'BEGIN { printf "%.1f", f / 1048576 }') MB with $(awk -v r="$res1" 'BEGIN { printf "%.1f", r / 1048576 }') MB resident"
}

line "- before closing, window $(has_window && echo open || echo closed), window processes $(window_count), the app is $(kind), Scooch processes $(scooch_count), the Dock reads $(dock_item)"
expect "while the window is open Scooch shows in the Dock" in_dock
close_window
sleep 3
line "- closed the window, window $(has_window && echo open || echo closed), window processes $(window_count), daemons $(daemon_count), Scooch processes $(scooch_count) $(scooch_listed) the daemon is $(daemon_kind), the Dock item $(dock_item), the daemon's menu bar windows $(icon_windows), the icon $(status where)"
expect "closing the window ends the window app" app_gone
expect "closing the window removes the window" window_gone
expect "the daemon stays after the window closed" daemon_alive
expect "with the window closed one Scooch process runs, the daemon" one_process
expect "the daemon's icon sits in the menu bar after the window closed" icon_shown
expect "the daemon's icon is in the menu bar that accessibility reads" reachable
expect "with only the menu bar icon Scooch is not in the Dock" not_in_dock
expect "with only the menu bar icon the daemon runs as a UI element" [ "$(daemon_kind)" = UIElement ]
limited 20 screencapture -x -R 0,0,3000,40 "$out/menu-bar.png" && line "- the menu bar kept as menu-bar.png"
quiet_minute "after the window closed"

line
line "#### Open Scooch from the menu"
line "- $(open_menu)"
line "- the menu reads $(status items)"
expect "the menu reads Open Scooch, On checked and Quit Scooch" reads_menu
expect "On is checked while Scooch is on" checked_on
line "- $(status press 'Open Scooch')"
if took=$(wait_for 20 has_window); then line "- the window came back after $took s"; else line "- no window within 20 s"; fi
sleep 2
expect "Open Scooch in the menu opens the window" has_window
expect "with the window open Scooch is in the Dock again" in_dock
expect "with the window open the app runs in the foreground" [ "$(kind)" = Foreground ]
expect "the window app that Open Scooch started makes no icon of its own" eval '! app_icon'
shot from-icon

line
line "#### On in the menu turns Scooch off with the window open"
press_item On
wait_for 30 state_off >/dev/null
wait_for 15 daemon_gone >/dev/null
sleep 3
line "- after On, saved on $(grep -c '"on": true' "$data/state.json"), wallpaper $(wallpaper), login item $([ -f "$plist" ] && echo present || echo gone), daemons $(daemon_count), the daemon's menu bar windows $(icon_windows), window $(has_window && echo open || echo closed), the daemon says $(grep 'quit from the menu bar' "$out/watch.log" | tail -2 | tr '\n' ' ')"
expect "On in the menu turned Scooch off" state_off
expect "off from the menu put the photo back" wallpaper_is_photo
expect "off from the menu removed the login item" no_plist
expect "off from the menu ended the daemon" daemon_gone
expect "the icon ends with the daemon" icon_gone
expect "the daemon's log says the menu bar turned Scooch off" grep -q 'quit from the menu bar, Scooch turned off' "$out/watch.log"
expect "the window stays open while Scooch is off" has_window
line "- $(press 'Turn on')"
wait_for 30 state_on >/dev/null
sleep 2
stand_in "Turn on in the window after On in the menu, through turn_on"
wait_for 40 rendered >/dev/null
wait_for 20 icon_shown >/dev/null
sleep 3
line "- after Turn on, saved on $(grep -c '"on": true' "$data/state.json"), wallpaper $(wallpaper), the icon $(status where)"
expect "Turn on in the window turned Scooch on again" state_on
expect "on again drew the desktop" rendered
expect "on again the daemon shows its icon" icon_shown
line "- the menu reads $(status items)"
expect "the menu reads Open Scooch, On checked and Quit Scooch again" reads_menu

line
line "#### Opening Scooch while only the icon runs"
close_window
sleep 2
line "- closed the window, window processes $(window_count), Scooch processes $(scooch_count)"
expect "the window closed, the window app ended and the daemon's icon stays" eval 'app_gone && icon_shown'
before=$(daemon_pid)
limited 20 open "$app" >/dev/null 2>&1
if took=$(wait_for 20 has_window); then line "- open Scooch.app showed the window after $took s"; else line "- open Scooch.app showed no window within 20 s"; fi
sleep 2
line "- window processes $(window_count), the same daemon $([ "$(daemon_pid)" = "$before" ] && echo yes || echo no)"
expect "opening Scooch while the icon runs shows the window" has_window
expect "opening Scooch while the icon runs makes one window process" [ "$(window_count)" = 1 ]
expect "opening Scooch keeps the same daemon" [ "$(daemon_pid)" = "$before" ]
to_front
before_front=$(front)
"$app/Contents/MacOS/scooch-app" --background >"$out/background-open.log" 2>&1 &
sleep 6
after_front=$(front)
line "- a second start with the hidden argument while the window app runs left $(window_count) window process, window $(has_window && echo open || echo closed), in front before $before_front and after $after_front, it says $(tr '\n' ' ' <"$out/background-open.log")"
expect "a background start while the app runs leaves one window process" [ "$(window_count)" = 1 ]
expect "a background start while the window is open leaves the window open and in front" eval 'has_window && [ "$after_front" = me.sohanbhat.scooch.window ] && [ "$before_front" = "$after_front" ]'
close_window
sleep 2
expect "the window closed again, the window app ended and the icon stays" eval 'app_gone && icon_shown'

on_again() {
  "$daemon" use "$photo" >>"$out/tray-on.txt" 2>&1
  wait_for 30 state_on >/dev/null
  stand_in "$1"
  wait_for 40 rendered >/dev/null
  wait_for 30 icon_shown >/dev/null
  sleep 3
  line "- Scooch on again $1, saved on $(grep -c '"on": true' "$data/state.json"), window processes $(window_count), Scooch processes $(scooch_count), the icon $(status where)"
}

line
line "#### Cmd+Q turns Scooch off"
limited 20 open "$app" >/dev/null 2>&1
wait_for 20 has_window >/dev/null
to_front
line "- the window $(has_window && echo open || echo closed), in front $(front)"
limited 15 osascript -e 'tell application "System Events" to keystroke "q" using command down' >/dev/null 2>&1
wait_for 30 app_gone >/dev/null
wait_for 30 state_off >/dev/null
wait_for 15 daemon_gone >/dev/null
sleep 3
line "- after Cmd+Q, window processes $(window_count), saved on $(grep -c '"on": true' "$data/state.json"), wallpaper $(wallpaper), login item $([ -f "$plist" ] && echo present || echo gone), daemons $(daemon_count)"
expect "Cmd+Q turned Scooch off" state_off
expect "Cmd+Q put the photo back" wallpaper_is_photo
expect "Cmd+Q ended the app process" app_gone
expect "Cmd+Q ended the daemon and its icon" eval 'daemon_gone && icon_gone'
on_again "after Cmd+Q"
expect "after Cmd+Q and a turn on the daemon shows its icon" icon_shown

line
line "#### The app menu's Quit Scooch turns Scooch off"
limited 20 open "$app" >/dev/null 2>&1
wait_for 20 has_window >/dev/null
to_front
line "- the app menu $(limited 30 osascript -e 'tell application "System Events" to tell (first process whose bundle identifier is "me.sohanbhat.scooch.window") to click menu item "Quit Scooch" of menu 1 of menu bar item 2 of menu bar 1' 2>&1 | head -c 200)"
wait_for 30 app_gone >/dev/null
wait_for 30 state_off >/dev/null
wait_for 15 daemon_gone >/dev/null
sleep 3
line "- after the app menu's Quit Scooch, window processes $(window_count), saved on $(grep -c '"on": true' "$data/state.json"), wallpaper $(wallpaper), daemons $(daemon_count)"
expect "the app menu's Quit Scooch turned Scooch off" state_off
expect "the app menu's Quit Scooch put the photo back" wallpaper_is_photo
expect "the app menu's Quit Scooch ended the app process" app_gone
expect "the app menu's Quit Scooch ended the daemon and its icon" eval 'daemon_gone && icon_gone'
on_again "after the app menu's Quit Scooch"

line
line "#### A quit the system sends to the window leaves Scooch on"
limited 20 open "$app" >/dev/null 2>&1
wait_for 20 has_window >/dev/null
old_window=$(window_pid)
old_daemon=$(daemon_pid)
line "- the system's quit $(limited 20 osascript -e 'tell application id "me.sohanbhat.scooch.window" to quit' 2>&1 | head -c 200)"
wait_for 20 app_gone >/dev/null
sleep 5
line "- after the quit, window process $old_window $(kill -0 "$old_window" 2>/dev/null && echo still runs || echo ended), window processes $(window_count), the daemon $old_daemon $(kill -0 "$old_daemon" 2>/dev/null && echo runs || echo ended), saved on $(grep -c '"on": true' "$data/state.json"), the icon $(status where)"
expect "a quit the system sends ends the window app and starts no other" app_gone
expect "a quit the system sends leaves Scooch on" state_on
expect "a quit the system sends to the window leaves the daemon and its icon" eval '[ "$(daemon_pid)" = "$old_daemon" ] && icon_shown'

line
line "#### Quit Scooch"
press_item 'Quit Scooch'
wait_for 30 state_off >/dev/null
wait_for 15 daemon_gone >/dev/null
sleep 3
line "- after Quit, window processes $(window_count), saved on $(grep -c '"on": true' "$data/state.json"), wallpaper $(wallpaper), login item $([ -f "$plist" ] && echo present || echo gone), daemons $(daemon_count), Scooch processes $(scooch_count)"
expect "Quit Scooch turned Scooch off" state_off
expect "Quit Scooch put the photo back" wallpaper_is_photo
expect "Quit Scooch removed the login item" no_plist
expect "Quit Scooch ended the daemon and its icon" eval 'daemon_gone && icon_gone'
expect "after Quit Scooch no Scooch process runs" no_scooch

line
line "#### A background start with Scooch off"
started=$(date +%s)
"$app/Contents/MacOS/scooch-app" --background >"$out/background-off.log" 2>&1
ended=$(( $(date +%s) - started ))
line "- the hidden start with Scooch off ended after $ended s, it says $(tr '\n' ' ' <"$out/background-off.log")"
expect "a background start with Scooch off ends at once" [ "$ended" -le 5 ]
expect "a background start with Scooch off leaves no app process" app_gone

line
line "#### Login with Scooch on"
from=$(wc -l <"$data/watch.log" 2>/dev/null || echo 0)
"$daemon" use "$photo" >"$out/tray-on.txt" 2>&1
wait_for 30 state_on >/dev/null
wait_for 30 icon_shown >/dev/null
sleep 3
line "- scooch use turned Scooch on, the login item's daemon shows its icon $(icon_shown && echo yes || echo no), window processes $(window_count)"
expect "a daemon started from the login item shows its icon" icon_shown
expect "a daemon started from the login item starts no window app" app_gone
launchctl bootout "gui/$(id -u)/$label" >/dev/null 2>&1
wait_for 15 daemon_gone >/dev/null
line "- logged out in effect, no daemon $(daemon_gone && echo yes || echo no), no app $(app_gone && echo yes || echo no), no icon $(icon_gone && echo yes || echo no)"
expect "the icon ends with the daemon at a log out" eval 'daemon_gone && icon_gone'
from=$(wc -l <"$data/watch.log" 2>/dev/null || echo 0)
launchctl bootstrap "gui/$(id -u)" "$plist" >"$out/login.txt" 2>&1
line "- launchd loaded the login item as at login, exit $?"
if took=$(wait_for 30 icon_shown); then line "- the daemon's icon came up $took s after the login item"; else line "- no icon within 30 s of the login item"; fi
close_prompts
sleep 4
watcher=$(daemon_pid)
logged=$(sed -n "$((from + 1)),\$p" "$data/watch.log" 2>/dev/null)
line "- daemon $watcher with parent $(ps -o ppid= -p "$watcher" 2>/dev/null | tr -d ' '), Scooch processes $(scooch_count) $(scooch_listed) the daemon says $(grep -E ' icon | helper parked ' <<<"$logged" | head -3 | tr '\n' ' ')"
line "- after the login, window $(has_window && echo open || echo closed), the icon $(status where), the daemon is $(daemon_kind)"
expect "after a login with Scooch on the icon is there" icon_shown
expect "after a login with Scooch on no window opens" window_gone
expect "after a login the app is not in the Dock" not_in_dock
expect "after a login one Scooch process runs, the daemon" one_process
expect "the daemon's watch.log has no icon start, since on macOS the daemon starts no app" eval '! grep -q " icon started " <<<"$logged"'
line "- in the traced daemon's log the first tick is line $(grep -n -m1 ' tick ' "$out/watch.log" | cut -d: -f1) and icon starts $(grep -c ' icon started ' "$out/watch.log")"
expect "the traced daemon ticked and started no icon app" eval 'grep -q " tick " "$out/watch.log" && ! grep -q " icon started " "$out/watch.log"'
no_zombie() { [ -n "$watcher" ] && kill -0 "$watcher" 2>/dev/null && ! ps -axo ppid=,stat= | awk -v d="$watcher" '$1 == d && $2 ~ /Z/' | grep -q .; }
sleep 60
line "- a minute later the daemon's children are $(ps -axo pid=,ppid=,stat=,comm= | awk -v d="$watcher" '$2 == d' | tr '\n' ';' | tr -s ' ')"
expect "a minute after the login the daemon runs with no defunct child" no_zombie
launchctl bootout "gui/$(id -u)/$label" >/dev/null 2>&1
wait_for 15 daemon_gone >/dev/null
sleep 3
line "- booted the daemon out, daemons $(daemon_count), the icon $(icon_gone && echo ended || echo stays)"
expect "the icon ends with the daemon" icon_gone
from=$(wc -l <"$data/watch.log" 2>/dev/null || echo 0)
launchctl bootstrap "gui/$(id -u)" "$plist" >/dev/null 2>&1
since_start() { if [ "$(wc -l <"$data/watch.log" 2>/dev/null || echo 0)" -lt "$from" ]; then cat "$data/watch.log"; else sed -n "$((from + 1)),\$p" "$data/watch.log"; fi 2>/dev/null; }
heard=$(wait_for 60 icon_shown >/dev/null && echo yes || echo no)
sleep 3
line "- the login item started the daemon again, its icon $([ "$heard" = yes ] && echo "came within 60 s" || echo "did not come within 60 s"), Scooch processes $(scooch_count), window processes $(window_count)"
line "- the daemon's lines since that start $(since_start | sed '/^$/d' | paste -sd '|' - | sed 's/|/ | /g' | cut -c1-1200)"
expect "the restarted daemon showed its icon within 60 s" [ "$heard" = yes ]
expect "a daemon that starts again leaves one Scooch process" one_process
stand_in "the login, through the login item"
wait_for 40 rendered >/dev/null
wait_for 20 icon_shown >/dev/null
sleep 3
line "- Scooch is on with only the daemon and its icon for the rest of the probe, Scooch processes $(scooch_count), window $(has_window && echo open || echo closed)"
expect "with only the icon one Scooch process runs" one_process
quiet_minutes "with only the icon and no window"
if [ "$quiet_least" != 0 ]; then
  line "- no minute of those five was free of wakes, so five more minutes are measured, and a timer of 60 s or less would wake every minute of both"
  quiet_minutes "with only the icon, a second time"
fi
expect "the daemon with only its icon had a minute with no wake from idle, so no timer of 60 s or less runs in it" [ "$quiet_least" = 0 ]

line
line "#### A replaced app file starts nothing while the window is closed"
old_daemon=$(daemon_pid)
program="$app/Contents/MacOS/scooch-app"
cp -p "$program" "$program.new" && mv -f "$program.new" "$program"
touch "$data/probe-nudge" && rm -f "$data/probe-nudge"
sleep 8
line "- after the program file was replaced and the data folder changed, window processes $(window_count), the daemon $([ "$(daemon_pid)" = "$old_daemon" ] && echo is the same || echo changed), the icon $(icon_shown && echo stays || echo is gone), Scooch on $(state_on && echo yes || echo no)"
expect "a replaced window program with the window closed starts no window process" app_gone
expect "a replaced window program leaves the daemon and its icon" eval '[ "$(daemon_pid)" = "$old_daemon" ] && icon_shown'

line
line "#### The icon lock"
python3 -c 'import fcntl, sys, time; f = open(sys.argv[1], "a"); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); time.sleep(90)' "$data/icon.lock" >"$out/lock-holder.txt" 2>&1 &
holder=$!
wait_for 10 grep -q held "$out/lock-holder.txt" >/dev/null
started=$(date +%s)
"$app/Contents/MacOS/scooch-app" --background >"$out/background-locked.log" 2>&1
ended=$(( $(date +%s) - started ))
line "- with another process holding the lock, a background start ended after $ended s and says $(tr '\n' ' ' <"$out/background-locked.log")"
expect "a background start without the lock ends at once" [ "$ended" -le 5 ]
expect "a background start without the lock leaves no app process" app_gone
"$app/Contents/MacOS/scooch-app" >"$out/window-locked.log" 2>&1 &
wait_for 40 has_window >/dev/null
sleep 3
line "- a plain start without the lock, window $(has_window && echo open || echo closed), its menu bar windows $(layer_windows "$(window_pid)"), it says $(tr '\n' ' ' <"$out/window-locked.log" | head -c 300)"
expect "a plain start without the lock shows its window" has_window
expect "a plain start without the lock makes no icon" eval '! app_icon'
close_window
wait_for 15 app_gone >/dev/null
expect "the window without the lock ends its process when it closes" app_gone
kill "$holder" >/dev/null 2>&1
wait "$holder" 2>/dev/null
started=$(date +%s)
"$app/Contents/MacOS/scooch-app" --background >"$out/background-free.log" 2>&1
ended=$(( $(date +%s) - started ))
sleep 2
line "- with the lock free again a background start ended after $ended s and says $(tr '\n' ' ' <"$out/background-free.log"), window processes $(window_count), the daemon's icon $(status where)"
expect "with the lock free a background start still ends at once and makes no window app" eval '[ "$ended" -le 5 ] && app_gone'
expect "with the lock free the daemon keeps the only icon" icon_shown
cp "$data/watch.log" "$out/daemon-watch.log" 2>/dev/null
