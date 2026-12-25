open() { setup tab.new "{\"mod\":\"astrolabe-studio\",\"props\":{\"bare\":true,\"board\":\"$1\"}}"; sleep 3; }
sb() { "$sandbox" "$@" >/dev/null 2>&1 || echo "failed: $*"; sleep 0.4; }
sleep 5
open studio-looks
step after
step wire - click 460 421
step bent - click 655 530
step part - click 345 294 3
step change - click 1210 173
sb key Escape
sb click 345 294; sb hold Shift_L; sb click 345 421; sb click 345 547; sb release Shift_L
step three
setup tab.close
rm -rf "$root/home/mods/astrolabe-studio" && cp -R "$repo/scripts/fork/old-studio" "$root/home/mods/astrolabe-studio"
sleep 4
open studio-looks
step before
step before-wire - click 460 421
