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

You need macOS 14 or newer and Apple silicon. Download `Dictiny-….pkg` from the [latest release](https://github.com/wawan93/dictiny/releases/latest) and open it. The installer puts the app into `~/Library/Input Methods`, where macOS looks for input methods, and starts it. It closes System Settings if they are open.

The package isn't notarized by Apple, because that takes a paid developer account, so macOS blocks it at first. Close the warning, open System Settings → Privacy & Security, scroll down and click “Open Anyway”.

On the first start macOS asks two questions. Allow both:

1. to enable the Dictiny input method. macOS warns that the developer of an input method can see what you type. It says so about every input method; Dictiny doesn't handle your keystrokes, except for its own hotkey and Esc while recording. If you choose to hold 🌐, it also gets notified about the other modifier keys, and ignores them;
2. to use the microphone.

From then on macOS starts the app by itself.

To update, install the new package over the old version. macOS may ask for the permissions again. To uninstall, choose “Выйти” (Quit) in the menu and delete `~/Library/Input Methods/Dictiny.app`.

### From source

You need a current stable [Rust](https://rustup.rs) and the Xcode Command Line Tools (`xcode-select --install`). The script downloads the models (46 MB), builds the app and installs it. To update, run `git pull` and the script again.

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
| Right-click the icon | Menu: language, hotkey, copy the last text, quit |

Start speaking when the icon turns red. Bluetooth headphones need about a second to switch their microphone on.

No 🎤 key? Choose another one in the menu: ⌥Space, ⌃⌥Space or holding 🌐 (fn).

With 🌐 you dictate only while the key is down. A short press and shortcuts such as fn ↓ work as before: pressing another key cancels the dictation.

If no text field is focused, the text goes to the clipboard.

## Limitations

- The menu is in Russian only.
- Each dictation is recognized in one language. “Auto” chooses between Russian and English; Ukrainian has to be selected in the menu. English terms inside Russian speech mostly come out in Cyrillic.
- A single very short word, such as “No”, may be lost.
- Developed and tested on macOS 27 on Apple silicon. Older versions and Intel Macs are untested.

## How it works

Dictiny is an input method of the `palette` type, like Apple's own dictation and the emoji panel. It works next to the keyboard layout rather than instead of it, and macOS lets it insert text at the cursor.

macOS reacts to 🎤 before any app does, so while Dictiny runs, the keyboard sends F20 instead. Quitting the app gives the key back to the system.

🌐 is a modifier, like ⇧, and can't be a hotkey by itself. The app watches changes of modifiers, which needs no permission. Other keys aren't visible to it that way; it only checks whether any was pressed together with 🌐.

| File | What it does |
| --- | --- |
| `src/app.rs` | Menu bar icon, menu, states |
| `src/input_method.rs` | Input method, text insertion |
| `src/keyboard.rs` | Turns 🎤 into F20 and back |
| `src/hotkey.rs` | Global hotkeys |
| `src/worker.rs` | Thread that owns the microphone (`src/audio.rs`) and the models (`src/engine.rs`) |
| `vendor/tinyasr` | Unmodified sources of [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) at `c2e03f2`. They are kept here because the original repository takes about 2 GB with its models |

The tests recognize phrases spoken by the macOS voices Milena, Samantha and Lesya:

```bash
scripts/fetch-models.sh
cargo test
```

`scripts/install.sh` signs the app with your first “Apple Development” certificate, or with the one in `SIGN_IDENTITY`. Without a certificate the signature is ad hoc, and macOS may ask for the permissions again after every build.

`scripts/release.sh` builds the installer, `target/Dictiny-<version>.pkg`. If the keychain has Developer ID certificates, it also signs and notarizes it; the setup is described in the script.

## License

[MIT](LICENSE). TinyASR and its models are licensed under [Apache 2.0](vendor/tinyasr/LICENSE).

This is an independent project, not affiliated with Telegram.
