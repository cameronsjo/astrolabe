open() { setup tab.new "{\"mod\":\"astrolabe-studio\",\"props\":{\"bare\":true,\"board\":\"$1\"}}"; sleep 3; }
sb() { "$sandbox" "$@" >/dev/null 2>&1 || echo "failed: $*"; sleep 0.4; }
sleep 5
open build-loop
step loop
setup tab.close
open studio-looks
step wire - click 460 421
step bent - click 655 530
step bent-less - drag 679 595 679 470
step part - click 770 578 3
step moved - drag 890 263 850 345
sb click 345 294; sb hold Shift_L; sb click 345 421; sb click 345 547; sb release Shift_L
step three
sb hold Shift_L
step framed - drag 700 200 1255 650
sb release Shift_L
step all - key a Control_L
step doubled - key d Control_L
sb key z Control_L; sb click 345 421
step renamed - key Return
sb key Escape; sb key c Control_L; sb move 500 700 560 690
step pasted - key v Control_L
setup app.theme '{"name":"astrolabe-light"}'
appearance light
step light
