Output docs/demo.gif
Require llmrace
Set FontSize 14
Set Width 1280
Set Height 640
Set Theme "Catppuccin Mocha"
Set WindowBar Rings
Set Padding 18
Set TypingSpeed 10ms
Set CursorBlink true

# Four real models stream a paragraph live, side by side.
# q when the race is done — then the verdict and the podium.
Type "llmrace openrouter=anthropic/claude-haiku-5.5 openrouter=x-ai/grok-4.20 openrouter=deepseek/deepseek-v4.1-flash-1214 openrouter=minimax/minimax-m3.1-flash -n 3 --warmup 1 --winner --out target/demo.md"
Enter
Wait+Screen@90s /finished/
Sleep 3s
Type "q"
Sleep 5s
