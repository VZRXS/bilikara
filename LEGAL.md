# Legal Notice

This document describes the intended use, legal boundaries, and responsibility allocation for **bilikara**.

This document is not legal advice. If you plan to use this project in a commercial, public, institutional, or high-risk environment, please consult a qualified legal professional and verify all applicable platform terms, copyright rules, and third-party licenses.

## 1. Project Scope

**bilikara** is a local / LAN karaoke queue and playback management tool.

The source code of this project is licensed under the Apache License, Version 2.0. The license applies only to this project's own source code and documentation, unless otherwise stated.

The license does **not** grant any license or permission to:

- videos, music, lyrics, subtitles, cover images, danmaku, metadata, or other media content from Bilibili or any other platform;
- trademarks, logos, brand names, or visual assets owned by third parties;
- user accounts, cookies, tokens, memberships, paid content, restricted content, or platform APIs;
- BBDown, FFmpeg, PyInstaller, browsers, operating systems, or any other third-party software.

## 2. Content Rights

This project does not provide, host, sell, license, or authorize any video, audio, karaoke, music, subtitle, lyric, or other media content.

Users are solely responsible for ensuring that they have the necessary rights, permissions, licenses, or legal basis to access, download, cache, play, perform, display, or otherwise use any content with this software.

Using this project does not exempt users from copyright law, platform terms of service, performance rights, public display rules, venue licensing requirements, or any other applicable legal obligations.

## 3. Bilibili and Other Platforms

This project is not affiliated with, endorsed by, sponsored by, or officially associated with Bilibili or any other content platform.

If you use this project with Bilibili links, Bilibili video IDs, embedded players, APIs, cookies, account login data, or downloaded/cacheable media, you are solely responsible for complying with Bilibili's terms, rules, and applicable laws.

bilikara refuses the content that Bilibili marks as licensed (series, films, documentaries and shows), as a course, for an uploader's supporters only, or as sold. It does so even if that content is free at the moment or the signed-in account has paid for it. Videos without such a mark are not reviewed: a missing refusal is no statement about their rights.

This project does not grant permission to bypass access controls, technical restrictions, account restrictions, regional restrictions, paid-content restrictions, anti-abuse systems, or any other platform restrictions.

## 4. Third-Party Download and Processing Tools

Native desktop builds dynamically load FFmpeg libraries (libav). BBDown is
deprecated since v0.9: native builds no longer bundle or invoke it. Retained
legacy source builds may still invoke BBDown and the FFmpeg programs.

These tools are independent third-party projects. They are not owned by this project unless explicitly stated.

Users and redistributors are responsible for reviewing and complying with the licenses, notices, usage restrictions, and legal requirements of all third-party tools they install, bundle, distribute, or invoke.

Relevant references:

- BBDown: https://github.com/nilaoda/BBDown
- FFmpeg legal information: https://ffmpeg.org/legal.html
- FFmpeg project: https://ffmpeg.org/

## 5. Local Cache and Downloaded Media

This project may temporarily cache media files locally for playback purposes. The cache holds a few songs around the current one. It is emptied when the software ends; what a phone could not remove because the system ended the app is removed at the next start.

Cached or downloaded media files are not part of this project's licensed source code. The rights to such media remain with their respective copyright holders and platforms.

Users must not redistribute, sell, publicly provide, or otherwise exploit cached/downloaded media unless they have the necessary rights and permissions.

## 6. Public Performance and Commercial Use

The license permits commercial use of this project's own source code.

However, commercial use of this software together with third-party media content, platform content, music, videos, lyrics, public playback, venue playback, paid events, livestreams, or customer-facing services may require separate permissions, licenses, or legal review.

This project does not provide such permissions or licenses.

In particular, users should not assume that a technically working playback or caching workflow is legally authorized for commercial or public use.

## 7. Account Credentials, Cookies, and Login Data

Some workflows may involve Bilibili cookies, QR-code login, account tokens, or locally stored account data.

Users are responsible for protecting their own accounts and credentials.

Do not share, publish, commit, upload, or distribute cookies, tokens, `BBDown.data`, configuration files, logs, or any other files that may contain private account data.

The project authors are not responsible for account loss, data exposure, unauthorized access, platform penalties, or other consequences caused by user handling of credentials or login data.

## 8. No Circumvention or Abuse

This project is not intended to be used for:

- copyright infringement;
- unauthorized downloading, caching, redistribution, or public performance;
- bypassing paid access, membership restrictions, DRM, account restrictions, or technical protection measures;
- mass scraping, automated abuse, or platform rule violations;
- operating a commercial content service without proper rights;
- impersonating this project, its authors, Bilibili, BBDown, FFmpeg, or any other third party.

## 9. Trademarks and Branding

Names such as Bilibili, FFmpeg, BBDown, and any other third-party names, marks, or logos belong to their respective owners.

The project name **bilikara** identifies this open-source project. Forks, modified builds, or redistributed versions should not imply official endorsement by the original project authors unless explicitly authorized.

## 10. Warranty Disclaimer

This project is provided "as is", without warranty of any kind.

The project authors and contributors are not liable for any claim, damage, copyright dispute, platform penalty, data loss, account issue, legal liability, or other consequence arising from use, modification, distribution, deployment, or redistribution of this software.

See the `LICENSE` file for the full license text.

## 11. Redistributors and Packagers

If you redistribute this project, publish binary releases, provide installation packages, or bundle third-party tools, you are responsible for:

- including the `LICENSE` and `NOTICE` files of this project, and stating which of its files you changed;
- preserving notices and license texts for third-party components;
- verifying whether bundled FFmpeg binaries are LGPL, GPL, or otherwise configured;
- verifying whether bundled BBDown binaries or other tools have additional terms;
- making clear that media content and platform access are not licensed by this project;
- not misleading users into believing that the package grants commercial content rights.

## 12. Contact

If you believe that this project, or an entry of its shared song catalog, infringes your rights, please open a [content removal request](https://github.com/VZRXS/bilikara/issues/new?template=content-removal.yml) with sufficient details for review. The catalog holds links and descriptions of videos, never the videos themselves. Requests are public: do not include identity documents or private contact data.