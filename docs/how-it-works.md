# How it works

```
 your computer                                          your friend's PC
┌────────────────────────────┐                        ┌──────────────────────────┐
│ Claude Code (locked down)  │                        │ Deskside.exe             │
│   │ MCP, through a pipe    │   QUIC, end-to-end     │   permission checks      │
│ deskside-helper ───────────┼───────────────────────▶│   files, commands,       │
│   live view in your browser│   encrypted, direct    │   screen, undo journal   │
└────────────────────────────┘   or relayed           └──────────────────────────┘
       only ever asks                                        only ever answers
```

| Folder | What it is |
|---|---|
| `crates/core` | Pairing codes, the handshake, the protocol, the network layer |
| `crates/host` | The friend's side without a window: permissions, commands, files, screen, undo |
| `crates/app` | The friend's window |
| `crates/helper` | The helper's program: connection, tools for Claude, live view, launcher |

## Why QUIC and not gRPC or a web service

Both PCs are usually behind home routers, which accept outgoing connections and drop incoming ones. gRPC needs one side to be reachable, so it would take a server in the middle that somebody runs, pays for and has to be trusted with the traffic.

[iroh](https://iroh.computer) gives QUIC connections between two PCs that both dial out. They meet through a public relay and then switch to a direct path when the routers allow it. QUIC carries many streams at once, so a large file does not hold up a screenshot, and each request gets its own stream that can be cancelled by itself. Deskside knows whether the path is direct, and sends lighter pictures when it is not.

It also makes the one-way rule simple. In QUIC each side states how many streams the other may open. The helper says zero.

## Pairing

1. The friend's app picks five random words.
2. Both sides run them through Argon2id and derive two keys: the friend's temporary network identity, and a key for proofs.
3. The helper computes that identity and dials it. No server of ours is involved, and the words are never sent.
4. The helper proves it knows the words, then the friend's app does. Both proofs include a value taken from this one TLS connection.
5. Both screens show the same four digits, and the friend clicks Allow. After five attempts that end without that click, the words are replaced.

If the connection drops, the same helper can come back for ten minutes without asking again. A restarted helper program has a new identity and needs a new click.

## Permission checks

Everything is decided on the friend's PC, in [`risk.rs`](../crates/host/src/risk.rs) and [`paths.rs`](../crates/host/src/paths.rs). The helper's side is told the outcome and cannot influence it.

A short list of PowerShell reports, such as `Get-Process | Sort-Object CPU`, runs without asking. The list names every allowed command and option; anything not on it counts as a change.

## Undo

File changes go through [`journal.rs`](../crates/host/src/journal.rs). Before a file is touched, a copy goes into the session's folder under `%LOCALAPPDATA%\Deskside`, and a record is written to disk. Undo works backwards through the records, and if a file was edited by someone else in the meantime, that version is kept too.

## Commands

Each command runs in a Windows job object. Stop, a timeout, closing the window or a crash of Deskside ends the command and everything it started. When the session ends, programs that finished commands left open with a visible window stay; anything without one is ended.

If the connection drops while a command runs, the command carries on, and Claude can pick up its output after the reconnect. An installer is not cut off by a moment of bad Wi-Fi.

Administrator commands start a second copy of Deskside through the normal Windows prompt. It takes exactly one command over a private pipe, checks that it is the one that was approved, and ends it if the pipe closes.

## Locking Claude down

`deskside-helper` starts Claude Code with its own tools removed and none of the helper's instructions, memory, hooks, plugins, connected accounts or permission mode. Turning tools off is not enough for that; see [`claude.rs`](../crates/helper/src/claude.rs). Web search is available, and each search asks the helper first, because a search could carry private text away.

Conversations are not saved on the helper's computer, because they contain what Claude saw on the friend's PC.

One thing Deskside cannot remove: in Claude Code, a line that starts with `!` runs a command on *your own* computer. Do not paste text from your friend that starts with it.
