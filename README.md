<img src="crates/app/assets/icon.png" width="72" alt="">

# Deskside

**Your Claude Code, working on a friend's PC, with their permission.**

A friend's printer, game, or laptop is acting up. They are not technical, and you are the person they call. With Deskside they open one small program and send you five words. Claude Code on *your* computer can then work on *theirs* the way it works on yours: run commands, edit files, see the screen, use the mouse. They watch every step and can stop it at any moment.

They need no account, no installation, no settings and no Claude subscription.

| Your friend | You |
|---|---|
| Opens Deskside and sends you five words | Run `deskside-helper` and paste them |
| Checks the number, clicks **Allow** | See "Connected" and talk to Claude as usual |
| Watches, answers questions with buttons, or clicks **Stop** | Watch their screen live in your browser |

## See it

<table>
<tr>
<td width="390"><a href="docs/media/session.mp4"><img src="docs/media/session.gif" width="370" alt="Film of a whole session in the friend's window: the five words, Sam asking to connect, the click on Allow, Claude fixing the printer step by step, one question, and the end."></a></td>
<td valign="middle">

**What your friend sees**, in 41 seconds

1. The five words go out through any chat.
2. They check the number and click **Allow**.
3. Every step appears as it happens. Deskside, the little one on the dock, acts it out: he types, carries papers and pushes the mouse.
4. When something serious comes up, he holds up a sign, and Claude waits for a click.
5. When it is over he leaves, and so does all access.

This is the real program, played with a made-up printer problem. [Watch it sharper as a video.](docs/media/session.mp4)

</td>
</tr>
</table>

| Five words to send | Who wants in, and how much Claude may do |
|:---:|:---:|
| <img src="docs/images/waiting.png" width="330" alt="The words maple otter violin comet lantern, a button to copy them, and the line: Nobody is connected."> | <img src="docs/images/allow.png" width="330" alt="Sam wants to help, the number 4821, three choices for what Claude may do, and the buttons Allow and No."> |
| **Every step, while it happens** | **A question, with exactly what will run** |
| <img src="docs/images/working.png" width="330" alt="A list of what Claude has done, switches for the screen and the mouse, an Undo button and Stop."> | <img src="docs/images/question.png" width="330" alt="Claude asks to update the graphics driver. It uses administrator rights. The exact command is shown above Yes and No."> |

<!-- computer use -->

### Claude at the mouse

<a href="docs/media/computer-use.mp4"><img src="docs/media/computer-use.gif" width="860" alt="On another PC, Claude opens Paint and draws a snowman with the mouse. A small figure runs along next to the pointer, and the Deskside window on the right lists every step."></a>

Real footage: Claude on another PC, asked to draw a snowman in Paint with nothing but the mouse and keyboard. It took two minutes; this plays six times faster. Little Deskside runs along next to the pointer, so your friend always sees who is moving it. [Video at three times the speed](docs/media/computer-use.mp4)

## Start

**Your friend** (Windows 10 or 11): send them **[yafi-s.github.io/deskside](https://yafi-s.github.io/deskside/)**. The page explains the download in plain words.

**You** need [Claude Code](https://claude.com/claude-code), signed in, and the helper program:

- **Windows:** download [deskside-helper.exe](https://github.com/yafi-s/deskside/releases/latest/download/deskside-helper.exe) and open it. It asks for the five words and starts Claude.
- **macOS** (Apple silicon) and **Linux** (x64):

  ```
  curl -L -o deskside-helper https://github.com/yafi-s/deskside/releases/latest/download/deskside-helper-$(uname -s | sed 's/Darwin/macos/;s/Linux/linux/')
  chmod +x deskside-helper
  ./deskside-helper
  ```

`deskside-helper check` tells you whether your side is ready, and `deskside-helper --help` lists the options.

## What Claude can do there

- **Commands.** PowerShell with a folder that carries over between calls, background jobs, and administrator commands through the normal Windows prompt.
- **Files.** Read, write, edit, search, move, copy, delete and download. Edits keep a file's encoding and line endings. Every file change can be undone.
- **Screen, mouse and keyboard.** Claude's own computer use, on your friend's PC: it looks, clicks, types, drags, scrolls and holds keys in any app, several actions in one go. Your friend sees the mouse move, with a small companion running next to it, and takes over by touching it.
- **People.** Short messages to your friend, and questions they answer by clicking a button.

It is not built for any particular kind of problem. Whatever your friend could do at the keyboard, Claude can attempt.

## What your friend controls

They choose how much Claude may do, and can change it at any time:

- **Ask me before each change** (the default). Looking is free; anything else needs a click, and one click can cover all changes of a kind. The mouse and keyboard need one Yes, and Claude can then click and type by itself until your friend turns that off.
- **Let Claude work.** Changes, software and settings go ahead, and so do the mouse and keyboard. Only serious things ask.
- **Just look.** Nothing can be changed.

In every mode Deskside asks before Claude uses administrator rights (once per session, like Windows itself), and before commands that would delete whole folders, erase a disk, restart the PC, change security settings, accounts, backups or what starts by itself, touch saved passwords, send files away, or run code that Deskside cannot read. PowerShell's own parser tells it what a command contains. The known places of saved passwords, keys and wallets are off limits to the file tools. When your friend touches the mouse, Claude waits.

## It only goes one way

Your friend gets no access to your computer or your Claude.

- Your side dials out and accepts nothing. It allows the other side to open zero streams and send zero messages, and a [test](crates/core/src/net.rs) checks that.
- Claude starts without any tools for your computer, and without your instructions, memory, plugins, hooks or connected accounts.
- Claude Code asks *you* before it connects to a new code or sends one of your files, so nothing on your friend's PC can talk it into either.
- Your friend cannot type to Claude. They can only click the choices it offers.

## Limits you should know

- **A command can do anything your friend's Windows account can.** The checks on commands catch mistakes; they are not a sandbox. Undo covers file changes made with the file tools, not commands, installed programs or Windows settings.
- **Text and pictures on your friend's PC can contain instructions aimed at Claude.** Deskside removes hidden characters, marks that content as untrusted, and gives Claude nothing on your side to misuse. A visible trick could still lead Claude to do something wrong *on your friend's PC*.
- **Your friend's PC could learn your Claude account name.** Claude Code tells Claude the name or email you are signed in with and the folder it runs in, and Deskside cannot remove that. Claude is told not to share private information, but do not rely on that against a hostile PC.
- **What Claude looks at goes to Anthropic**, as with anything you show Claude. The Allow screen says so.
- **The program is not signed yet**, so Windows warns the first time it is opened. See the [download page](https://yafi-s.github.io/deskside/).
- Windows' own administrator prompts and the lock screen cannot be seen or clicked remotely, and games in exclusive fullscreen appear black.
- Programs with a window that Claude opened, such as a game, stay open when the session ends. Anything it left running out of sight is ended.
- The two PCs find each other through [iroh](https://iroh.computer)'s free public relays, which cannot read the traffic but come with no guarantee of being up. The two PCs then try to connect directly. In a test between a home network and a data centre, that gave 44 ms per request, half a second per screenshot and 5 MB a second. When their networks do not allow it, everything goes through a relay at about 50 KB a second: fine for commands and edits, a few seconds for a screenshot, slow for large files.

[How it works](docs/how-it-works.md) has the details, and [SECURITY.md](SECURITY.md) lists what Deskside will never do.

## Use it from your normal Claude sessions

You can add Deskside to a regular Claude Code or Claude Desktop session as an MCP server:

```
claude mcp add deskside -- /path/to/deskside-helper mcp
```

That session keeps its access to your own computer, so something misleading on your friend's PC could reach it. Running `deskside-helper` by itself does not have this problem and is the recommended way.

## Build it yourself

Install [Rust](https://rustup.rs), then:

```
cargo build --release
cargo test --workspace
```

`Deskside.exe` is the friend's window and only builds on Windows. `deskside-helper` builds everywhere. The tests draw every screen of the window into `target/screens`.

MIT licence. [Things made by others](docs/third-party.md). Deskside is a free hobby project. It is not made or endorsed by Anthropic; Claude, and the character that plays little Deskside, belong to Anthropic.
