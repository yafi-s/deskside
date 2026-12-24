# Security

Deskside lets one person's AI operate another person's computer. That only makes sense if the person at that computer is always in charge, and if the helper is not put at risk either.

## Reporting a problem

Please use [private vulnerability reporting](https://github.com/yafi-s/deskside/security/advisories/new) and not a public issue. If you believe someone is misusing Deskside against you, close its window: that ends all access immediately.

## What Deskside will never do

Changes that break any of these will not be accepted:

- Run on the friend's PC without a visible window, or let the window be hidden or disguised.
- Start by itself, install a service, or stay behind after the window is closed.
- Accept a helper without a click on that PC, use a fixed or preset code, or allow unattended access.
- Let the helper change the friend's permission settings.
- Hide an action from the friend's list, or keep permanent access.
- Weaken antivirus or Windows security settings to make itself work.

## Who is protected from what

| Risk | What Deskside does |
|---|---|
| A stranger guesses the code | Five random words are 64 bits, stretched with Argon2id (128 MB). A decline makes the code useless. |
| Someone who saw the code connects first | The Allow prompt shows the name they typed and a number that must match the helper's screen. |
| Someone sits between the two PCs | Both sides prove they know the code over this exact TLS connection. The matching number is committed to before it is revealed, so each attempt is one blind guess in 10,000, and the code is replaced after five. |
| Relay or lookup operators listen in | They see that two random identities are talking, their internet addresses, and how much. The content is encrypted end to end. |
| The friend's PC is infected and attacks the helper | It cannot open streams to the helper, and it cannot steer the helper to an address of its choosing. Sizes are capped, text is cleaned, pictures are decoded and encoded again, and files land in one folder under names the helper's side chose. Claude has no tools for the helper's PC, and Claude Code asks the helper before connecting to a new code or sending a file. |
| Text on the friend's PC misleads Claude | It is marked as untrusted and hidden characters are removed. The friend's permission settings still apply. **This can still go wrong on the friend's PC.** |
| Claude makes a mistake | File changes can be undone. Serious actions ask in every mode. Stop ends running commands, queued changes, and anything left running without a window. **Commands cannot be undone.** |
| A scammer uses Deskside on a victim | The warning is on the first screen, access needs a click, nothing persists, and the window stays visible. No program can fully prevent this. |

## Honest limits

- A command that has been approved runs as the friend's own Windows account. It could click Deskside's buttons, start something that keeps running, or read files that the file tools refuse. What a command contains is read with PowerShell's own parser before it runs, but that is a guard against mistakes, not a wall.
- After the friend has agreed to the Windows administrator prompt once, a second copy of Deskside with those rights stays until the helper leaves, the friend presses Stop, or 15 minutes pass without use. It takes orders only from the Deskside that started it, over a private pipe. A malicious program that already runs on that PC and controls Deskside could use it during that time.
- To find a direct path, each side tells the other its internet, home network and VPN addresses. `deskside-helper --relay-only` avoids that, at the cost of speed.
- The friend can see and copy everything Claude does on their PC, including what you ask it to write there.
- Releases carry [build attestations](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations). Check one with `gh attestation verify Deskside.exe -R yafi-s/deskside`. They are not code-signed yet; [signing.md](docs/signing.md) says what is missing.
