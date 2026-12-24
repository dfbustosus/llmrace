Output docs/demo-tui.gif
Set FontSize 14
Set Width 1400
Set Height 800
Set Theme "Catppuccin Mocha"
Set WindowBar Rings
Set Padding 16
Set TypingSpeed 8ms
Set Framerate 20
Set CursorBlink false

# Two real local models (Ollama) race a built-in coding check set in the live
# TUI, then the same race is repeated to show run-to-run spread.
# From the repo root, with `ollama pull llama3.2:3b qwen2.5:3b` done:
#   cargo build --release && PATH="$PWD/target/release:$PATH" vhs docs/demo-tui.tape
Hide
Type "clear"
Enter
Show
Type "llmrace ollama=llama3.2:3b ollama=qwen2.5:3b --preset coding -n 6 --warmup 1 --out target/demo.md"
Enter
Sleep 4s
Screenshot "target/demo-mid.png"
Wait+Screen@90s /finished/
Sleep 5s
Screenshot "target/demo-end.png"
Type "q"
Sleep 1s
Type "clear"
Enter
Type "llmrace ollama=llama3.2:3b ollama=qwen2.5:3b --preset coding -n 3 --warmup 1 --repeat 3 --no-tui --out target/demo-repeat.md"
Enter
Wait+Screen@180s /Repeat summary/
Sleep 7s
Screenshot "target/demo-repeat.png"
