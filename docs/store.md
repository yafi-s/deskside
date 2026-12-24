# Putting Deskside in the Microsoft Store

For the owner of this repository. Checked against Microsoft's documentation on December 24, 2026 (Store Policies 7.20).

**What it brings.** Microsoft signs the package for free, so a friend who installs from the Store gets no blue SmartScreen box. The `Deskside.exe` on the download page stays unsigned. The Store does not help there, so the page should then link to the Store.

**How likely it is.** Uncertain. Two of Microsoft's written rules speak against Deskside as it is; see [what could go wrong](#what-could-go-wrong). Trying costs nothing but time.

## Before you start

1. **Run the test.** On GitHub: Actions, Store package, Run workflow. It has never run yet, so it may need a fix or two before it is green. Its log compares two packages:
   - `real` is the one to submit. All four changes must say True, and "Something kept private" must say False.
   - `plain` lacks the `unvirtualizedResources` capability. If it gives the same result, the capability may not be needed, which would remove the biggest obstacle. Do not remove it on this evidence alone: the cloud machine is an administrator on Windows Server. Repeat the comparison on a normal Windows 11 account first. Otherwise Claude's repairs could silently have no effect.
2. **Add a way to report bad AI output inside the app**, such as a "Report a problem" link in the window. Policy 11.16 requires a way to report, and the app has none today. The listing and the privacy page do mention one.
3. **Build with `--no-default-features`.** The character in the normal build belongs to Anthropic. The workflow does this. The same goes for screenshots.
4. **Ask Anthropic.** Their [trademark guidelines](https://www.anthropic.com/legal/trademark-guidelines) want advance approval for uses of their marks. Write to marketing@anthropic.com that an independent, free, open source program says it works with Claude, and keep the answer.
5. **Publish the privacy page.** Pushing `site/privacy.html` to `main` does it. Check that https://yafi-s.github.io/deskside/privacy.html opens.

## Steps

### 1. Account

1. Open https://storedeveloper.microsoft.com and click **Get started for free**. Start there; other ways in lead to the old, paid form.
2. Choose **Individual developer**. It is free, and meant for hobby projects. If Deskside is part of your trade or business, Microsoft wants a Company account. You cannot switch later.
3. Sign in with a personal Microsoft account. Have a government ID and your phone ready for a photo of the ID and a selfie.
4. Check the publisher name before you confirm it. Everyone sees it in the Store.

### 2. Name and package

1. In [Partner Center](https://aka.ms/submitwindowsapp): **New product**, **MSIX or PWA app**, type `Deskside`, **Check availability**, **Reserve product name**. The reservation lasts three months. If the name is taken, change both `DisplayName` values in the manifest to the name you get.
2. Open **Product management**, **View app identity details**. Copy the three values into the PUT-... places in [`AppxManifest.xml`](../packaging/AppxManifest.xml), exactly as shown, and commit. The publisher value already begins with `CN=`; replace the whole old value, so that `CN=` is there once.
3. Run the workflow again and download **Store package**. Inside is `Deskside.msix`. (On a PC with the Windows SDK, `packaging\build-msix.ps1` makes the same file from `dist\Deskside.exe`.)

For every later upload, raise `Version` in the manifest. It cannot start with 0 and has to end in `.0`, so it differs from the version in `Cargo.toml`.

### 3. Submission

Click **Start submission** and fill in each page.

**Pricing and availability**

| Question | Answer |
|---|---|
| Markets | All |
| Audience | **Private audience** for the first try, with the Microsoft account addresses of one or two friends. You can go from private to public, but never back. |
| Discoverability, once public | **Available but not discoverable**, **Direct link only**. Your friends come through your link, and strangers cannot come across it by searching. |
| Price | Free |

**Properties**

| Question | Answer |
|---|---|
| Category | Utilities + tools |
| Personal information | **Yes**, it accesses and transmits it |
| Privacy policy | https://yafi-s.github.io/deskside/privacy.html |
| Website | https://yafi-s.github.io/deskside/ |
| Support contact | An email address you read. Friends have no GitHub account. |
| Purchases outside the Store | No |
| Tested for accessibility | No, until you have done Microsoft's whole list |
| Alternate drives | Leave on |
| Data in OneDrive backups | **Off** |
| Pen and ink | No |
| **Incorporates generative AI features** | **Yes** |

**Age ratings.** Choose the category for utilities or communication. Answer that there is no violence, sex, drugs, gambling or purchases; that people can exchange information with each other (helper and friend); that personal information is shared with a third party, with consent; and that location is not shared. I could not see the current questions, so read each one.

**Packages.** Upload `Deskside.msix`. Leave only Windows desktop ticked.

**Store listing (English, United States)**

*Description.* The first sentence has to name what Deskside depends on (policy 10.2.4).

> Deskside only works together with a helper: someone you know who runs the free deskside-helper program and has their own Claude Code subscription. You need no account and no subscription yourself.
>
> When your PC acts up, open Deskside and send the five words on the screen to the person who helps you. Check that you both see the same number, click Allow, and their AI assistant, Claude, can look for the problem and fix it on your PC. You see every step and can end it at any moment.
>
> You decide how much is allowed. Claude can ask before each change, work on its own and ask only about risky things, or just look. Claude can run commands, change files, see your screen and, if you allow it, use the mouse and keyboard. For some repairs Windows itself asks for administrator permission, and only you can answer.
>
> THIS PRODUCT USES LIVE GENERATIVE AI. Claude, made by Anthropic, writes its messages and chooses its actions during the session. It can make mistakes. Changes made with the file tools can be undone, but commands cannot. If it says or does something harmful, click Stop and report it to the support contact on this page.
>
> WHAT IS SHARED. While connected, your helper and Claude can see your screen and open files, so close anything private first. Deskside collects nothing for itself. The connection is encrypted between the two PCs.
>
> WARNING. Only use Deskside with someone you know, who you asked for help. Microsoft, your bank and the police never ask you to open a program like this. If a stranger sent you here, do not install it.
>
> Deskside does not start by itself and leaves no access behind. Uninstalling keeps the undo copies in the folder AppData\Local\Deskside, which you can delete. Deskside does not work on Windows in S mode.
>
> Deskside is an independent open source project. It is not made or endorsed by Anthropic or Microsoft. Claude is a trademark of Anthropic.

*Short description*

> Let someone you know, and their AI assistant, fix your PC while you watch. Send five words, click Allow, and stop it whenever you like. Needs a helper with Claude Code. Uses live generative AI.

*Product features*

- Nobody connects without your click
- Every step is listed while it happens
- One click stops everything
- Asks before changes, as often as you choose
- Undo for changes made with the file tools
- Encrypted between the two PCs

*Search terms* (at most seven; names of other products are not allowed): `remote help`, `pc help`, `fix my pc`, `tech support`, `remote assistance`, `family help`

*Copyright and trademark info*

> MIT licence. Claude is a trademark of Anthropic, PBC. Deskside is not affiliated with Anthropic.

*Pictures.* Screenshots must be PNG and at least 1366x768; one is required, four are better. Take current ones of the words, the Allow question, a session and the end. This puts them on a plain background of the right size and makes the 300x300 app tile icon, all in `packaging/listing`:

```
python packaging/make-assets.py --listing one.png two.png three.png four.png
```

**Submission options.** Paste the following.

*runFullTrust*

> Deskside is a classic Win32 desktop program written in Rust. It runs PowerShell commands, reads and changes files, takes screenshots and sends mouse and keyboard input on the user's own PC, so that a person the user has invited can repair it. None of this works inside an app container. It runs with the user's normal rights, only while its window is open, and only after the user clicks Allow.

*unvirtualizedResources*

> The purpose of Deskside is to repair the user's PC, so its changes have to be real for the rest of the PC. Many faults are in AppData or HKEY_CURRENT_USER: a damaged settings file, a wrong printer or proxy setting, a game's configuration. With virtualization on, new files in AppData and writes to HKEY_CURRENT_USER can go to a private copy that the broken program never sees. The repair looks successful and has no effect, and it would disappear when Deskside is uninstalled. The places cannot be listed in advance, because they depend on the fault, so excluded folders and keys are not enough. Deskside itself writes only one folder of its own, AppData\Local\Deskside, with the session record and undo copies. Sessions older than 30 days are deleted when it is opened, and the listing and the privacy policy say how to remove the folder.

*Notes for certification.* Put in a real email address, and a link to a short video of a whole session.

> Hello, and thank you for testing. Deskside has two sides, so it needs a second computer.
>
> 1. Open Deskside on the test PC. It shows five words. Nothing else happens until a helper connects.
> 2. On another computer with Claude Code installed and signed in, run deskside-helper.exe from https://github.com/yafi-s/deskside/releases/latest and type the five words.
> 3. On the test PC, check the number, choose "Let Claude work" and click Allow.
> 4. On the other computer, ask for something, such as "make a text file on the desktop".
> 5. Click Stop on the test PC.
>
> If you have no Claude account, write to EMAIL with a time and I will be the helper. A video of a whole session is at LINK.
>
> Deskside always runs with normal rights and is useful without administrator rights. If a repair needs them, it starts one approved command through the normal Windows prompt, which only the person at the PC can answer. It installs no service or driver and does not start by itself. It runs PowerShell for commands that the user has allowed. The only server it needs is the public relay network of iroh.computer.

Then **Submit for certification**. Microsoft says up to three business days; approving the capabilities can add time. If it fails, the report names the policy. Fix it and submit again, or write to reportapp@microsoft.com.

## What could go wrong

Most serious first.

1. **`unvirtualizedResources` may be refused.** Microsoft describes it as meant for certain games by Microsoft and its partners. Windows Terminal uses it too, but that is Microsoft's own app. See below for what is left then.
2. **Administrator commands.** One [Microsoft page](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-prepare) says that apps needing elevation for any part of their functions are not accepted. Deskside works without it, but one feature uses it. If this is the reason given, make a Store version without administrator commands.
3. **PowerShell.** The same page advises against starting PowerShell and says Store apps must work in S mode, where PowerShell is blocked. Deskside cannot work there.
4. **It looks like malware.** Remote control, commands from elsewhere, screenshots and `-ExecutionPolicy Bypass` are also what a backdoor does. The package is scanned, and signing does not change what a scanner thinks. If Defender names the file, [send it to Microsoft](https://www.microsoft.com/wdsi/filesubmission) as a wrong detection. This is worth doing for the download on the website today.
5. **Scams.** A tester may see a tool for support fraud. The warnings, the Allow click and the visible window are the answer to that.
6. **Testing.** Policy 10.3 lets them fail what they cannot test, and a tester may not have Claude. Hence the video and the offer to be the helper.
7. **Anthropic's name.** The app and the listing have to say "Claude" to be honest about what is happening. Without permission, the Store or Anthropic can object (policy 11.2). The name in the title or the icon, Claude's character, or anything that looks official makes that likelier. The clay colour and the serif letters also resemble Anthropic's style.
8. **Generative AI.** Missing disclosure, or no way to report bad output (policy 11.16).
9. **Leftovers.** Undo copies stay after uninstalling (policy 10.2.7). The listing says so.

If the Store says no, the other way is to sign `Deskside.exe` yourself with a paid certificate from a recognised authority. The Store also accepts signed EXE and MSI installers, without these capabilities, but not unsigned ones.

## Why the package is built this way

- **Private copies.** Windows keeps new AppData files and all HKEY_CURRENT_USER changes of a packaged program to itself, unless the manifest turns that off. `desktop6:FileSystemWriteVirtualization` and `desktop6:RegistryWriteVirtualization` set to `disabled` do so from Windows 10 version 1903, and need `unvirtualizedResources`.
- **Why not only start PowerShell outside the package?** There is a [process setting](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute) for that (`PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY`). But Claude's file tools and undo run inside `Deskside.exe` itself and would still write to the private copy. If the capability is refused, both parts have to move to a process outside the package. That is a change to the program, and it is not certain that the Store would accept it.
- **No `allowElevation`.** Microsoft describes it for programs that elevate automatically, and approves it under strict criteria. Deskside itself starts with normal rights (`asInvoker`) and asks Windows for one command at a time. Windows Terminal does the same from the Store without this capability. The test cannot check this, because cloud machines have no Windows prompt. **Try one administrator command with the private Store version before going public**, also from an account that is not an administrator: there the second copy runs as another user, who may not be allowed to start the packaged program.
- **Working folder.** A packaged program does not start in its own folder. Deskside does not rely on it: commands start in the user's home folder.
- **Data folder.** `%LOCALAPPDATA%\Deskside`, the same as for the downloaded program, so earlier sessions can still be undone.
- **Windows 10 version 2004 or later**, because older versions do not know the way the manifest describes a desktop program. Processor: x64.
