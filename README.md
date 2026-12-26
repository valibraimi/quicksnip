# Quicksnip

A fast replacement for the Windows Snipping Tool. It stays in memory, so the selection box appears in about 0.15 seconds.

- **Win+Shift+S** or **PrtSc** freezes the screen
- Drag to select an area
- **Win+Shift+R** records instead: drag to select an area, then click **Stop** or press it again to finish
- The snip goes to the clipboard and is saved as a PNG in your Screenshots folder
- The recording goes to the clipboard and is saved as an MP4 in Videos\Screen Recordings, without sound
- **Esc** or right-click cancels

## Install

Requires Windows 10 or 11, [Rust](https://rustup.rs) and PowerShell.

```powershell
git clone https://github.com/valibraimi/quicksnip
cd quicksnip
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

This builds Quicksnip, copies it to `%LOCALAPPDATA%\Programs\Quicksnip`, and starts it now and at every sign-in. No admin rights needed.

To remove it, run `scripts\uninstall.ps1` the same way.

## Limitations

Windows hides keystrokes from Quicksnip while an administrator window has focus. The shortcuts open the regular Snipping Tool in that case.

A recording covers one monitor. Areas wider or taller than 4096 pixels are saved as HEVC, which some players and browsers cannot open.

## License

[MIT](LICENSE). Use it, change it and share it freely.
