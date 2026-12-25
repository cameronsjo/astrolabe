open() { setup tab.new "{\"mod\":\"astrolabe-studio\",\"props\":{\"bare\":true,\"board\":\"$1\"}}"; sleep 3; }
step loop tab.new '{"mod":"astrolabe-studio","props":{"bare":true}}'
setup tab.close
open studio-looks
step wires
"$sandbox" click 800 780 || true
step tab1 - key Tab
"$sandbox" key Tab || true
step tab2 - key Tab
step all - key a Control_L
step copied - key d Control_L
step undone - key z Control_L
