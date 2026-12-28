# Developing Phone Drop

```powershell
cargo test
cargo build --release
```

A Rust program with a small web server in it (axum). The phone's side is a Shortcut that talks to that server, or the
page in a browser.

| File | What it does |
| --- | --- |
| `src/main.rs` | Starts everything, the icon near the clock, one copy at a time |
| `src/server.rs` | The web server: one side for this computer, one for phones, and when to listen |
| `src/guests.rs`, `src/room.rs` | Who may connect, how many at a time and for how long; space on the disk promised to uploads |
| `src/encryption.rs`, `web/encrypt.html` | The certificates for encryption, and how a phone comes to trust them |
| `src/phones.rs`, `src/networks.rs`, `src/here.rs` | Linked phones and codes; approved networks; the networks the laptop is on |
| `src/inbox.rs`, `src/folder.rs`, `src/arrivals.rs` | What phones sent, the folder it goes to, and the message about it |
| `src/incoming.rs`, `src/multipart.rs` | Reading an upload while it comes in; large files go straight to their folder |
| `src/outbox.rs` | What waits for a phone |
| `src/send.rs`, `src/places.rs`, `src/notice.rs` | Sending without the page; the Start menu and Send to; the message in the corner |
| `src/zip.rs`, `src/photos.rs` | Folders and several files as one ZIP; what the iPhone's Photos app takes |
| `src/clipboard.rs`, `src/picture.rs` | The Windows clipboard; pictures, including the iPhone's HEIC |
| `src/update.rs`, `src/news.rs`, `src/fetch.rs` | Looking for a new version and getting it; checking its signature; asking GitHub |
| `src/ports.rs`, `src/awake.rs` | Which port phones and the page use, and who else has it; staying awake during large transfers |
| `src/firewall.rs`, `src/host.rs`, `src/autostart.rs`, `src/journal.rs` | Letting phones in; everything else that is Windows' own; the log |
| `web/laptop.html`, `web/phone.html` | The two pages, built into the program |
| `shortcuts/make.py` | Writes the Shortcut |
| `assets/make_icons.py` | Makes the icons in every size from `logo.webp` |

`--port`, `--data <folder>` and `--save-to <folder>` run a second copy for testing, with its own settings. It stays out of
your menus and keys. Files given to `PhoneDrop.exe` are sent to the phone, and `--copied` sends what is on the clipboard.
`PhoneDrop.exe --forget-phones`, run as administrator, removes the firewall rule.

## Testing the finished program

The scripts in `checks` start copies of their own on a pretend network, for example `python checks/network.py`. They need
Python with Pillow, and some use the clipboard for a moment and put its text back.

`arrive.py` and `many.py` test what arrives, also 1,000 photos in a row, and `together.py` what happens at the same time. `connect.py` tests reaching the laptop: names, ports,
the second code. It takes about two minutes. `security.py` does what a stranger could try, and takes about one.
`encryption.py` tests encryption with Python as the phone, and `encryption_pages.py` with both pages in a hidden Edge.

`python checks/pages.py` uses both pages in a hidden Edge. With a folder's name after it, it saves pictures of them there.

`python checks/update.py` builds an older and a newer version and lets the first replace itself with the second.

## The Shortcut

`python shortcuts/make.py` writes `shortcuts/unsigned/Phone Drop.shortcut`. iPhones only accept a signed one, so it has to be
signed again whenever it changes:

1. On a Mac, run `shortcuts sign --mode anyone --input "unsigned/Phone Drop.shortcut" --output "Phone Drop.shortcut"` in
   that folder, or use a signing service.
2. Put the SHA-256 of the unsigned file in `signed-from.txt`.
3. Add the new Shortcut to an iPhone and copy its iCloud link there. Put it in `link.txt` and the same SHA-256 in
   `link-from.txt`. The page uses the link because it saves people a step. While `link.txt` is empty, it hands out the
   file.

Two things that iOS does to imported Shortcuts: an **If** that compares with typed text loses that text, so
the laptop's answer says what to do and each **If** only asks whether there is a value. And folders in steps such as
**Save File** have to point to On My iPhone, or they need iCloud Drive.

## Publishing a version

Say what is new in `docs/whats-new.md`. Its list becomes the text on the download page and in the app. Commit, then:

```powershell
powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
```

This sends the version to GitHub, which builds the program and puts it on the download page. The script then signs it and
announces it in `update.txt`, which is what every Phone Drop reads.

- The signing key is in `.control-deck\signing-key.txt` in the publisher's user folder, the same one as for Sidelap, and never
  in this project. Keep a copy. Without it, installed copies accept no more updates.
