# Security policy

## Supported versions

Only the [latest release](https://github.com/Metehan120/zanui/releases/latest) gets security fixes. Update before you report a problem, in case it's already fixed.

## Report a vulnerability

**Please don't open a public issue.** Email [zanuiapp@proton.me](mailto:zanuiapp@proton.me) with:

- what the problem is, and what someone could do with it
- the steps to reproduce it, or a small example
- your ZanUI version or commit, and your operating system

Leave out sign-in tokens, API keys and other people's data. If a token of yours was exposed, revoke ZanUI's access in your AniList settings.

ZanUI is a hobby project made by one person, so I can't promise a reply time or pay for reports. I'll reply as soon as I can. Please give me a reasonable time to release a fix before you publish the details. If you'd like, I'll credit you in the [release notes](UPDATES.md).

## What counts

For example:

- a provider plugin that gets around its limits, such as reading your files, running code outside its sandbox, or connecting to a site that ZanUI should have blocked
- a sign-in token or API key that leaks, for example into a file, a log or a request to the wrong site
- a file, backup, image or server response that makes ZanUI run code or write where it shouldn't
- a problem with the downloads, the update check or [zanuiapp.moe](https://zanuiapp.moe/)

These don't:

- **What a provider plugin shows, or the site it uses.** Plugins aren't part of ZanUI. Contact whoever made it.
- **AniList and other services.** Report those to them.
- **Crashes and bugs with no security risk.** [Open an issue](https://github.com/Metehan120/zanui/issues) instead.

If a library ZanUI uses has the problem, report it to that project first. Tell me too if ZanUI is affected.
