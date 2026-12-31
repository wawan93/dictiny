<img src="resources/icon.svg" width="128" height="128" alt="">

# Dictiny

[По-русски](README.ru.md)

Replaces the built-in dictation of macOS. Press 🎤, speak, and the text appears at the cursor.

Speech is recognized on your Mac by [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR), an open model from Telegram. The whole interface is one icon in the menu bar.

- **Private.** The app makes no network connections. Sound and text stay on the Mac.
- **Fast.** Half a minute of speech takes about 0.4 s to recognize on Apple silicon.
- **Three languages.** Russian, English and Ukrainian, with punctuation and paragraphs.
- **Few permissions.** It needs the microphone, but not Accessibility access, and it doesn't touch the clipboard while a text field is focused.

## Installation

You need macOS 14 or newer and Apple silicon. Download `Dictiny-….dmg` from the [latest release](https://github.com/wawan93/dictiny/releases/latest), open it, drag Dictiny to Applications and start it from there.

The app isn't notarized by Apple, because that takes a paid developer account, so macOS blocks it at first. Close the warning, open System Settings → Privacy & Security, scroll down and click “Open Anyway”.

On the first start Dictiny installs its input method, which it types with. It closes System Settings if they are open. macOS asks two questions, allow both:

1. to enable the Dictiny input method. macOS warns that the developer of an input method can see what you type. It says so about every input method; Dictiny doesn't handle your keystrokes, except for its own hotkey and Esc while recording. If you choose to hold 🌐, it also gets notified about the other modifier keys, and ignores them;
2. to use the microphone.

To have Dictiny start when you log in, turn on “Запускать при входе” (Open at Login) in its menu. “Выйти” (Quit) is there too; to open it again, use Applications or Spotlight.

To update, quit Dictiny and replace it in Applications with the new version. macOS may ask about the microphone again. Version 0.1.0, which came as a package, is replaced automatically. To uninstall, quit Dictiny, delete it from Applications, and then delete `~/Library/Input Methods/Dictiny.app`.

### From source

You need a current stable [Rust](https://rustup.rs) and the Xcode Command Line Tools (`xcode-select --install`). The script downloads the models (46 MB), builds the app and puts it into Applications. To update, run `git pull` and the script again.

```bash
git clone https://github.com/wawan93/dictiny.git
cd dictiny
scripts/install.sh
```

## Usage

| Action | Result |
| --- | --- |
| Press 🎤 (F5) | Start dictating; press again to finish |
| Hold 🎤 | Dictate while the key is down |
| Esc | Cancel |
| Click the icon | Same as pressing 🎤 |
| Right-click the icon | Menu: language, hotkey, copy the last text, open at login, quit |

Start speaking when the icon turns red. Bluetooth headphones need about a second to switch their microphone on. If there is no sound after a second and a half, for example because AirPods are busy with your phone, Dictiny restarts the microphone once. If that doesn't help either, the icon shows a problem and its menu says which.

No 🎤 key? Choose another one in the menu: ⌥Space, ⌃⌥Space or holding 🌐 (fn).

With 🌐 you dictate only while the key is down. A short press and shortcuts such as fn ↓ work as before: pressing another key cancels the dictation.

If no text field is focused, the text goes to the clipboard.

## Limitations

- The menu is in Russian only.
- Each dictation is recognized in one language. “Auto” chooses between Russian and English; Ukrainian has to be selected in the menu. English terms inside Russian speech mostly come out in Cyrillic.
- A single very short word, such as “No”, may be lost.
- Developed and tested on macOS 27 on Apple silicon. Older versions and Intel Macs are untested.

## How it works

Dictiny is two programs. The app in Applications listens and recognizes, and a small input method inserts the text at the cursor. It is of the `palette` type, like Apple's own dictation and the emoji panel: it works next to the keyboard layout rather than instead of it. macOS looks for input methods only in `~/Library/Input Methods`, so the app carries it inside and puts it there. The input method starts and quits together with the app, and gets the text through a socket in the user's folder.

macOS reacts to 🎤 before any app does, so while Dictiny runs, the keyboard sends F20 instead. Quitting the app gives the key back to the system.

🌐 is a modifier, like ⇧, and can't be a hotkey by itself. The app watches changes of modifiers, which needs no permission. Other keys aren't visible to it that way; it only checks whether any was pressed together with 🌐.

| File | What it does |
| --- | --- |
| `src/app.rs` | Menu bar icon, menu, states |
| `src/bin/dictiny-input-method.rs` | Input method: inserts text |
| `src/input_method.rs` | Installs and switches on the input method, talks to it |
| `src/login_item.rs` | Starting at login |
| `src/keyboard.rs` | Turns 🎤 into F20 and back |
| `src/hotkey.rs` | Global hotkeys |
| `src/worker.rs` | Thread that owns the microphone (`src/audio.rs`) and the models (`src/engine.rs`) |
| `vendor/tinyasr` | Unmodified sources of [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) at `c2e03f2`. They are kept here because the original repository takes about 2 GB with its models |

The tests recognize phrases spoken by the macOS voices Milena, Samantha and Lesya:

```bash
scripts/fetch-models.sh
cargo test
```

`scripts/install.sh` signs the app ad hoc, so macOS may ask about the microphone after every build. To avoid that, name your own certificate in `SIGN_IDENTITY`.

`scripts/release.sh` builds the disk image, `target/Dictiny-<version>.dmg`.

## License

[MIT](LICENSE). TinyASR and its models are licensed under [Apache 2.0](vendor/tinyasr/LICENSE).

This is an independent project, not affiliated with Telegram.
