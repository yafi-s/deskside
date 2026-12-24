# Signing Deskside

For the owner of this repository. Checked on December 24, 2026.

Windows warns about programs without a signature, and its virus protection trusts them less. There are three things to do about that, from quick to thorough.

## 1. Tell Microsoft that a detection is wrong (free, today)

If Windows Security says that it found a threat in `Deskside.exe`, send that exact file to https://www.microsoft.com/wdsi/filesubmission. Sign in, choose **Software developer**, and say that it was detected wrongly. Name the threat as your friend's PC showed it (Windows Security, Virus & threat protection, Protection history).

Text to paste:

> Deskside is a free, open source remote help tool: https://github.com/yafi-s/deskside. The person at the PC opens it, reads five words to someone they know, and has to click Allow. It shows a visible window the whole time, does not install itself, does not start by itself, and ends when it is closed. It runs commands and uses the mouse only for that session, which is probably why it was detected. The source code and the build are public.

Every new version is a new file and may have to be sent again. A signature helps because it stays the same.

## 2. Sign it (about $10 a month)

Azure Artifact Signing is Microsoft's own service. Individuals can use it in the US and Canada. It needs a paid Azure subscription. The certificate shows your legal name, city, state and country to everyone who looks at the file.

1. In the [Azure portal](https://portal.azure.com), use a paid subscription whose billing account is of the type Individual, with the name and address on your ID.
2. Under the subscription's **Resource providers**, register `Microsoft.CodeSigning`.
3. Create an **Artifact Signing account** (Basic). Note its region, which decides the endpoint, such as `https://eus.codesigning.azure.net/`.
4. Give yourself the role **Artifact Signing Identity Verifier**, then request a **Public** identity validation of the type **Individual**. Have your ID, a phone with Microsoft Authenticator, and a utility bill or bank statement ready.
5. Create a **Public Trust** certificate profile with that validation.
6. Let GitHub sign: create an Entra app with a federated credential for this repository, and give it the role **Artifact Signing Certificate Profile Signer**. [Azure's guide](https://github.com/Azure/artifact-signing-action/blob/main/docs/OIDC.md) has the details. Tags need a credential of their own.
7. In this repository's settings, under **Secrets and variables, Actions**, add
   - the secrets `AZURE_CLIENT_ID`, `AZURE_TENANT_ID` and `AZURE_SUBSCRIPTION_ID`,
   - the variables `SIGNING_ENDPOINT`, `SIGNING_ACCOUNT` and `SIGNING_PROFILE`.

From then on, every release is signed by itself. The blue "Windows protected your PC" box can still appear at first: it goes away once enough people have downloaded a version, which Microsoft does not promise a number for.

## 3. Microsoft Store (free, but may be refused)

Programs from the Store get no blue box at all, because Microsoft signs them. Two of its rules speak against Deskside, so this may not work. See [store.md](store.md).
