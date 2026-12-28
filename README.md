<img src="assets/icon_256.png" width="88" align="right" alt="">

# Phone Drop

Copy something on your iPhone and paste it on your Windows laptop. Or the other way round. Text, screenshots, photos,
videos and files.

![Phone Drop on a laptop and on an iPhone, with a few things sent each way](docs/hero.webp)

- **Nothing to install on the phone.** It uses the Shortcuts app that every iPhone already has.
- **Lands where you want it:** text on the clipboard, photos in Photos, files in Downloads or in the Files app.
- **No address to remember.** On the laptop, press **Win + Alt + P** to send what you copied, or right-click a file.
- **Private:** it works over your own Wi-Fi, your phone's hotspot or the USB cable. No account, no cloud.
- **Light:** one small program that uses next to nothing while it waits near the clock.

**[Download for Windows](https://github.com/Inderdeep-Singh02/phone-drop/releases/latest)**

## Set up

You need Windows 11 or 10, and an iPhone or iPad.

![The code on the laptop, and the three steps on the phone](docs/setup.webp)

1. Put `PhoneDrop.exe` somewhere it can stay, and open it. Windows may say that it doesn't know the publisher: click
   **More info > Run anyway**. Its page opens in your browser.
2. Click **Use on** with your network's name. Windows asks for permission once.
3. Scan the code with your phone's camera. On the page that opens, tap **Add Phone Drop**, **Link this phone** and
   **Run Phone Drop**.

The first few times, your phone asks for permission. Choose **Always Allow**.

If a friend gave you the Shortcut, just run it: it scans the code itself.

## Phone to laptop

- **Something you copied:** run **Phone Drop**, then paste on the laptop.
- **Photos and files:** select them and choose **Share > Phone Drop**. They land in Downloads, or in a folder you choose in
  **Settings**, up to 5 GB each. HEIC photos become JPGs and keep their date and place.
- **A screenshot:** run **Phone Drop** within two minutes of taking it. On newer iPhones, save it first with the
  checkmark. Run it again to send what you copied instead.

A message on the laptop tells you when something has arrived. Click it to see the files.

To run it quickly, add it to the Home Screen, the Control Center, or **Settings > Accessibility > Touch > Back Tap**.

## Laptop to phone

Send it from the laptop, whichever way is closest:

| | |
| --- | --- |
| **Something you copied** | Press **Win + Alt + P**. Works for text, pictures, and files copied in Explorer. |
| **A file or folder** | Right-click it, then **Show more options > Send to > Phone Drop**. On Windows 10, right-click and **Send to**. A folder arrives as a ZIP file. |
| **Several things, or something to type** | Open Phone Drop from the Start menu or its icon near the clock. Drop files on the page or type there. |

Then run **Phone Drop** on your phone and choose **Get it**. Text is copied, photos and videos go to Photos, and files go
to the Files app, under **On My iPhone > Phone Drop**. Pictures and videos that not every iPhone can show in Photos, such as
WebP, go to the Files app too. Things wait for an hour.

With more than one phone linked, choose on the page who gets it. **Win + Alt + P** and **Send to** follow that choice, and
**Any phone** means whichever comes first. To tell phones apart, rename them in **Settings**.

If another program already uses Win + Alt + P, Phone Drop takes **Ctrl + Alt + Shift + P**. A right-click on the icon near
the clock shows which one you have.

## Other phones

The page behind the code does both directions too, in any phone's browser, also on Android. Photos you save from it go to
Photos, and other files to your browser's downloads. When several files wait, **Download all** gets them as one ZIP file.
The page also shows how to make your own Shortcuts.

## Turning it off and on

- To stop it, right-click its icon near the clock and choose **Quit**. Your phone can't reach the laptop then, and what was
  still waiting for your phone is gone.
- To start it again, press the Windows key, type **Phone Drop** and press Enter.
- With **Start with Windows** ticked in **Settings**, it comes back by itself the next time you sign in.

## Updates

When a new version is out, Phone Drop says so. Click **Update** on its page, and it downloads the new version, replaces itself
and is back in a few seconds. Your phone stays linked, and what is waiting for it stays there.

It asks GitHub for the newest version once a day, and when you open its page. It sends nothing about you, your laptop or what
you send. Every update is signed, and Phone Drop refuses one that doesn't come from the publisher. To turn this off, untick
**Look for new versions** in **Settings**.

## Is it safe?

- It only listens on networks you approved. On any other network it is off.
- The code links one phone, once, within 10 minutes. A photo of it is no use to anyone afterwards.
- Each phone gets an address of its own. With it, a phone can send things and collect what is waiting. It can't look at
  your files or at what was sent before, except to fetch something again within 10 minutes.
- **Settings** lists the linked phones and when each was last here. **Remove** shuts one out at once. Don't share a
  Shortcut that you made with your own address in it.
- Its page on the laptop only opens for you, not for others who are signed in on the same laptop, and not for websites.
- Documents and programs that arrive are marked as coming from elsewhere, like a browser's downloads, so Windows warns
  before running one.
- **It is not encrypted on the way unless you turn that on**, so only approve networks you trust, like your home Wi-Fi or your
  own hotspot. For networks that others use too, turn on **Encrypt what is sent** in **Settings**, link your iPhone again and
  tap **Set it up** on its page. Do that at home: your iPhone then trusts a certificate that this laptop made, for this laptop
  only. To undo it, remove **Phone Drop on ...** on the iPhone under **Settings > General > VPN & Device Management**.
- What you send never goes through the internet. The program only goes there to look for [updates](#updates), and your phone
  gets the Shortcut from Apple's iCloud.

## If something doesn't work

| Problem | Try |
| --- | --- |
| The phone can't find the laptop | Open Phone Drop on the laptop: if something keeps phones out, it says what. Check that both are on the same network, then choose **Settings > Show code** and open **Didn't work?**. |
| It stopped working with a VPN on | Turn the VPN off on the phone and on the laptop, or allow devices on the local network in its settings. |
| You're on guest, hotel, school or office Wi-Fi | These often keep devices apart, and nothing on the laptop can change that. Turn on your phone's hotspot, connect the laptop to it, and approve it. |
| It worked until the laptop got another address | The phone was linked with the code in numbers. Link it again, with the first code if your phone can open it. |
| You have another firewall or antivirus program | Allow Phone Drop in it too. |
| "This address doesn't work any more" | On the laptop, choose **Settings > Show code** and scan it. In a Shortcut you made, paste the new address from the page that opens. |
| "Could not find the shortcut" | It was added under another name, such as **Phone Drop 2**. In **Shortcuts**, touch and hold it, choose **Rename**, and call it **Phone Drop**. |
| It gets stuck at the top of the screen with a stop button | Your phone is waiting for your permission. Run it in the **Shortcuts** app and choose **Always Allow**. It asks once for text, once for photos and once for files. |
| "This shortcut can't access notifications" | On the phone, choose **Settings > Notifications > Shortcuts** and allow them. |
| It asks to link every time | Leave **Laptop address.txt** where it is, in the Files app under **On My iPhone > Phone Drop**. |
| Windows shows an error when you send hundreds of files with **Send to** | Send their folder instead, or copy the files and press Win + Alt + P. |
| Photos arrive as .heic | Install the free **HEIF Image Extensions** from the Microsoft Store. |

## Remove

In **Settings**, untick **Start with Windows** and **Show in the Start menu and under Send to**. Then right-click the icon near
the clock, choose **Quit**, and delete `PhoneDrop.exe`. Its list and settings are in `%LOCALAPPDATA%\PhoneDrop`, and its
firewall rule's name starts with **Phone Drop app**.

## More

[How it's built, and how to build it yourself](docs/developing.md) · [MIT licence](LICENSE)
