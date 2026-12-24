The first release of Deskside: your own Claude Code, working on a friend's PC, with their permission.

**For your friend** (Windows 10 or 11): send them [yafi-s.github.io/deskside](https://yafi-s.github.io/deskside/), or download `Deskside.exe` below. Nothing gets installed.

**For you:** `deskside-helper` for your system. The [README](https://github.com/yafi-s/deskside#start) has the steps. You also need [Claude Code](https://claude.com/claude-code).

**What it does**

- Five words connect the two PCs, end to end encrypted. Your friend checks a number and clicks Allow.
- Claude can run commands, work with files, and use the screen, mouse and keyboard on their PC. It has no tools for yours.
- Your friend sees every step, chooses how much Claude may do, answers with buttons, and can stop it or undo file changes at any time.

**Good to know**

- This is an early version by one person, and the programs are not code-signed. Windows shows a blue warning the first time; the download page explains it. If virus protection removes the file, do not turn the protection off; please [open an issue](https://github.com/yafi-s/deskside/issues) with the exact message.
- `SHA256SUMS.txt` and the build attestations let you check that the files were built from this repository: `gh attestation verify Deskside.exe -R yafi-s/deskside`.
