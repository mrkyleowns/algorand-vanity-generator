# Algorand Vanity Address Generator

Finds Algorand addresses that contain text you choose, such as `ALGO...` or `STREETPLENTY...`, on the CPU or an NVIDIA GPU. An RTX 5090 checks about **690 million addresses per second**. It can also make [Falcon-1024 addresses](#falcon-1024-addresses), which are built to resist quantum computers, at about 1 million per second.

There are two programs, built on the same search engine and with the same search options:

- **Algorand Vanity Generator**, a Windows 11 app ([how to use it](#desktop-app))
- **algorand-vanity**, a command-line program ([how to use it](#command-line-program))

Every result is an Algorand account with a standard 25-word recovery phrase: an ordinary account, unless you ask for Falcon-1024. Everything runs locally, and the program makes no network connections.

> **Whoever has a recovery phrase controls the account.** Read [Before you use an address](#before-you-use-an-address) before you send funds to one.

## Contents

**Using it**

- [What you need](#what-you-need)
- [Desktop app](#desktop-app)
- [Command-line program](#command-line-program)
- [Choosing a pattern](#choosing-a-pattern)
- [Word phrases](#word-phrases)
- [Falcon-1024 addresses](#falcon-1024-addresses)
- [Results](#results)
- [Before you use an address](#before-you-use-an-address)
- [All command-line options](#all-command-line-options)
- [Checking it works](#checking-it-works)
- [Speed and tuning](#speed-and-tuning)
- [Troubleshooting](#troubleshooting)

**Building and changing it**

- [Building from source](#building-from-source)
- [Running the tests](#running-the-tests)
- [Changing the code](#changing-the-code)

**How it works**

- [Technical overview](#technical-overview)
- [From seed to address](#from-seed-to-address)
- [The GPU search](#the-gpu-search)
- [Matching](#matching)
- [The Falcon-1024 search](#the-falcon-1024-search)
- [The CPU search](#the-cpu-search)
- [Saving results](#saving-results)
- [Inside the desktop app](#inside-the-desktop-app)
- [Security](#security)
- [Limits](#limits)

## What you need

| To do this | You need |
|---|---|
| Search on the CPU | A 64-bit Windows 11 computer |
| Search on the GPU | An NVIDIA GPU, RTX 30 series or newer, with its normal graphics driver |
| Build the command-line program | [Rust](https://rustup.rs/) and the Visual Studio C++ build tools |
| Build the app | The same, and [Node.js](https://nodejs.org/) |
| Change the GPU code | The same, and the [CUDA Toolkit 12](https://developer.nvidia.com/cuda-downloads) |

The CUDA Toolkit is not needed to run or build either program. Both have only been tested on Windows 11. If a computer has several NVIDIA GPUs, only the first one is used.

## Desktop app

### Installing it

Run `Algorand Vanity Generator_<version>_x64-setup.exe`. [Building the app](#building-the-app) explains how to make it. It installs for the current Windows user only. The installer is not code-signed, so Windows SmartScreen may warn about it.

### Your first search

1. On the **Dashboard**, type the text you want into **Prefix**. The box below the options says how rare that is and how long to expect.
2. Under **Search on**, choose CPU or GPU. The app picks the GPU if there is one it can use.
3. Under **Stop when**, choose when the search should end by itself.
4. Press **Start search**. Matching wallets appear in the list as they are found.
5. Choose **Export**, then **Wallets with recovery phrases**, and save the file somewhere safe. **Do this before you close the app: nothing is saved automatically.**

There are three kinds of search:

- **Prefix / suffix:** one address with your text at the start, at the end, or both at once.
- **Patterns:** any of several texts, at the start, at the end, at either end or anywhere. Type them in or load them from a file: a JSON list, or a text file with one pattern per line.
- **Word phrases:** any readable phrase made of common words, from the built-in list, the BIP-39 list or your own file.

### Pages

| Page | What it is for |
|---|---|
| **Dashboard** | Searching, live statistics and the wallets found |
| **Search history** | The last 200 searches, each with **Run again** |
| **GPU** | [Tuning](#speed-and-tuning) the GPU search and [checking](#checking-it-works) its results |
| **Settings** | Theme, default search, export folder, notifications, keeping the computer awake, and whether searches are remembered |
| **About** | Version, licenses and safety advice |

### The same options in both programs

The following sections explain the options for the command-line program. This is where they are in the app:

| Command-line option | In the app |
|---|---|
| Patterns, or a JSON file of them | **Patterns** on the dashboard, with **Load file** |
| `-s`, `-e`, `-a` | **Position in the address** |
| `-l` | **Look-alike digits** |
| `-f` | **Falcon-1024 addresses** |
| `--words` and its settings | **Word phrases**, and **More word options** below it |
| `-o` | **Stop when: Each found once** |
| `-g`, `-t` | **Search on** and **CPU threads** |
| `--gpu-window`, `--gpu-batch`, `--gpu-iters` | **Lookup table size**, **Keys per inversion** and **Keys per launch** on the GPU page |
| `--bench`, `--tune` | **Measure speed** and **Find fastest** on the GPU page |
| `--check` | **Check the GPU** on the GPU page |
| `-p` | **Export**. The app never saves wallets by itself. |

Only the app can look for a prefix and a suffix in the same address, or stop after a number of addresses.

### How the app treats recovery phrases

- **Nothing is saved automatically.** Phrases stay in memory until you export them. The app warns you before closing if any have not been exported.
- **Showing or exporting a phrase always asks first**, in a Windows dialog. A phrase is hidden again after two minutes and can't be copied. While it is on screen, the window is left out of screenshots.
- **Exported files are not encrypted.** They use the format described under [Results](#results), and exporting to an existing results file adds to it. The app warns you if the folder is synced to a cloud service it recognises, such as OneDrive.
- **Public addresses can be exported separately**, as CSV or JSON without any phrases.
- **No network access.** The page may only load its own files. WebView2, the part of Windows that draws it, is started with name lookups blocked and without its own Microsoft account sign-in.

Settings and the search history are kept in `%APPDATA%\org.algovanity.generator`. The history holds the text you searched for and the totals, never addresses or recovery phrases.

## Command-line program

[Install Rust and the C++ build tools](#building-from-source), then build it in the project folder:

```powershell
cargo build --release
```

The program is `target\release\algorand-vanity.exe`. Search for an address that starts with `WALLET` on the GPU:

```powershell
.\target\release\algorand-vanity.exe -g WALLET
```

Without `-g`, it searches on the CPU:

```powershell
.\target\release\algorand-vanity.exe ALGO
```

The search keeps going and saves matches as it finds them, to [`vanities.json`](#results) in the current folder. **Press `q` or Ctrl+C to stop.** Add `-o` to stop by itself as soon as each pattern has been found once.

The screen shows only addresses. The recovery phrases are in the results file.

The examples from here on shorten the path to `algorand-vanity`.

**The first GPU search takes longer to start**, about 17 seconds on the test computer, because the graphics driver first has to translate the GPU code for the card. The driver keeps the result, so later searches start in under a second. New GPU settings or a driver update mean another wait.

## Choosing a pattern

Addresses are 58 characters long and use only the letters `A`-`Z` and the digits `2`-`7`. There are no small letters, so it makes no difference whether you type `algo` or `ALGO`. The digits `0`, `1`, `8` and `9` never appear.

Each extra character makes a match 32 times rarer. Average time to find one pattern at the start of an address:

| Length | RTX 5090 (690 million per second) | Ryzen 7 9800X3D (about 900,000 per second) |
|---|---|---|
| 4 or fewer | under a second | 1 second |
| 5 | under a second | 37 seconds |
| 6 | 2 seconds | 20 minutes |
| 7 | 50 seconds | 11 hours |
| 8 | 27 minutes | 14 days |
| 9 | 14 hours | over a year |
| 10 | 19 days | |
| 11 | 1.6 years | |

These are averages. Any single search can finish much sooner or take several times longer.

### Progress bars

During a search, each pattern (up to four) has a bar showing how likely it is that a match would have turned up by now:

| Time searched | Bar |
|---|---|
| Half the average | 39% |
| The average | 63% |
| Twice the average | 86% |
| Three times the average | 95% |

The bar restarts when its pattern is found. It never reaches 100%, because every address is a fresh random try: a search at 95% isn't about to finish, it has just been unlucky so far, and the average time still to go is the same as at the start.

### Several patterns at once

List them, or put them in a JSON file such as `["algo", "rand", "rocks"]`:

```powershell
algorand-vanity -g algo rand rocks
algorand-vanity -g patterns.json
```

If the first pattern is the name of an existing file, that file is read. The GPU accepts up to 256 patterns.

### Look-alike spellings

Add `-l` to also accept digits that look like letters, so `WALLET` can be found as `W4LLET` or `WALL37`:

```powershell
algorand-vanity -g -l WALLET
```

| Letter | A | E | G | S | T | Z |
|---|---|---|---|---|---|---|
| Also accepts | 4 | 3 | 6 | 5 | 7 | 2 |

Each of these letters in your pattern doubles the chance of a match, with no measurable slowdown at the start of the address. `WALLET` has three, so matches come 8 times as often. Digits you type yourself are matched exactly. `-l` works with `-s`, `-e` and `-a`, but not with `--words`.

### Position in the address

| Option | Matches |
|---|---|
| `-s` | Start of the address (default, and the fastest) |
| `-e` | End of the address |
| `-a` | Anywhere in the address |

Combine them to accept more than one place. This finds `ALGA` at the start or at the end:

```powershell
algorand-vanity -g -s -e ALGA
```

The last character of an address is always one of `A E I M Q U Y 4`, so an `-e` pattern ending in anything else can never match and is refused.

## Word phrases

If you want something readable but don't mind what it says, `--words` looks for millions of phrases at once. It combines common words into every phrase of an exact length, then finds addresses that start with any of them, such as `LETTERS RAP` or `WILD RAISING`.

```powershell
algorand-vanity -g --words
algorand-vanity -g --words --phrase-len 13
algorand-vanity -g --words bip39
algorand-vanity -g --words mywords.txt
```

Average time between matches for two-word phrases, at 690 million addresses per second:

| Phrase length | Built-in list (5,000 words) | Built-in list with `--max-words 10000` | BIP-39 list |
|---|---|---|---|
| 11 | 18 seconds | 6 seconds | 1 minute |
| 12 (default) | 9 minutes | 3 minutes | 40 minutes |
| 13 | 5 hours | 1.5 hours | 1.4 days |
| 14 | 7 days | 2.1 days | 94 days |

| Option | Default | Meaning |
|---|---|---|
| `--phrase-len` | 12 | Exact number of letters in every phrase, 1 to 40 |
| `--max-parts` | 2 | Most words in a phrase, 1 to 4 |
| `--min-word-len` | 3 | Shortest word to use |
| `--max-words` | 5000 | Use only the first words of the list that qualify |
| `--keep-all-words` | off | Also use filler words, and offensive or sensitive ones |
| `--max-targets` | 100,000,000 | Refuse to make more phrases than this. 100 million take about 2 GB of GPU memory. |

A custom word file has one word per line, most common first, with only the letters A-Z. Two harmless words can still read badly when joined, so check a result before using it.

Word mode needs `-g` and only checks the start of the address. Phrases that are too short would match constantly, so they are refused.

## Falcon-1024 addresses

Algorand has a second kind of account that signs with Falcon-1024, a method designed to withstand quantum computers. Add `-f` to look for one of those instead:

```powershell
algorand-vanity -g -f ALGO
```

It works with every other search option, on the GPU and on the CPU.

**These recovery phrases only work as Falcon-1024 accounts.** They also have 25 words, and an ordinary Algorand wallet accepts them without complaint, but the same words belong to a different address there, which will look empty. So make sure that your wallet can import Falcon-1024 accounts before you use one, and note down what kind of account the words are for. The app and the results file mark these wallets. Algorand's own tool `algokey` can also check a phrase.

Making these keys is far more work, so use shorter patterns. Average time to find one pattern at the start of an address:

| Length | RTX 5090 (990,000 per second) | Ryzen 7 9800X3D (39,000 per second) |
|---|---|---|
| 4 or fewer | 1 second | 27 seconds |
| 5 | 34 seconds | 14 minutes |
| 6 | 18 minutes | 8 hours |
| 7 | 10 hours | 10 days |
| 8 | 13 days | 11 months |

With `--words` and the built-in list, 9 letters take about 20 seconds on the RTX 5090, 10 letters 8 minutes and 11 letters 4 hours. The default of 12 takes over 4 days, so set `--phrase-len`.

About 1 in 11 of the addresses that turn up has no usable key. They are left out of the counts, and never saved.

## Results

The command-line program saves matches to `vanities.json` in the current folder, or to the file given with `-p`. New matches are added to any already there.

```json
[
  {"target":"LETTERSRAP","public":"LETTERSRAP...","mnemonic":"25 recovery words...","placement":"Start","words":"LETTERS RAP"}
]
```

Each match is one line:

| Field | Contents |
|---|---|
| `target` | The pattern that was found |
| `public` | The address |
| `mnemonic` | The 25-word recovery phrase. **Keep it secret.** |
| `placement` | `"Start"`, `"End"`, or `{"Anywhere": 7}` with the number of characters before the match |
| `words` | Only in word mode: the phrase with spaces |
| `type` | Only for Falcon-1024 accounts: `"falcon-1024"` |

Files from older versions, with one field per line, still work.

**Many matches with short patterns.** A pattern of up to about five characters matches many times per second on a GPU, so use `-o` or the file will grow quickly. At most one key is saved from each GPU launch, about 40 per second on an RTX 5090, for the reason given under [Security](#security).

Saving is designed not to lose a match:

- Every save is flushed to the disk straight away, not left in memory.
- Only one search can use a results file at a time. Other programs can still read it. To run two searches at once, give each its own file with `-p`.
- If the file was cut off by a crash, it is repaired the next time you use it. The damaged original is kept as `vanities.json.damaged`.
- If a match can't be saved, the search stops and the match goes to `vanities.json.rescued`, in the same folder if possible, otherwise in the current or home folder. If that fails too, it is shown on the screen.

The `.damaged` and `.rescued` files contain recovery phrases, so protect them like the results file. The project's `.gitignore` leaves out every file whose name starts with `vanities` and contains `.json`. It can't recognise results saved under another name.

## Before you use an address

- **The results file is not encrypted.** Anyone who can read it controls every account in it. Don't commit or share it, and delete the entries you don't need.
- **Test the phrase first.** Import it into your wallet and check that it shows the same address before sending any funds.
- **Compare whole addresses.** Others can make an address that starts like yours, so a familiar start proves nothing.
- **Phrases from GPU searches end in `abandon abandon abandon abandon` and one last word.** That is expected with the default settings: [Security](#security) explains why. Phrases from CPU searches don't have this.
- **Be careful with GPU results from older versions.** Keys from the same GPU launch share most of their seed, so someone with one recovery phrase can work out the others. Version 0.5.0 and earlier saved several keys from the same launch. If you have given away a recovery phrase from such a run, don't use the other addresses found in it. Results saved since then come from separate launches.

## All command-line options

```text
algorand-vanity [OPTIONS] [PATTERNS]...
```

| Option | Default | Meaning |
|---|---|---|
| `PATTERNS` | | One or more texts to look for, or the name of a [JSON file](#several-patterns-at-once) |
| `-s`, `--start` | on, unless `-a` or `-e` is given | Match at the start |
| `-e`, `--end` | off | Match at the end |
| `-a`, `--anywhere` | off | Match anywhere |
| `-l`, `--lookalikes` | off | Accept [look-alike digits](#look-alike-spellings) |
| `-f`, `--falcon` | off | Make [Falcon-1024 accounts](#falcon-1024-addresses) |
| `-o`, `--once` | off | Stop once each pattern has been found |
| `-p`, `--path <PATH>` | `vanities.json` | File to save matches in |
| `-t`, `--threads <N>` | all | CPU threads, up to 128 |
| `-g`, `--gpu` | off | Search on the GPU |
| `--gpu-window <BITS>` | 16 | GPU [tuning](#speed-and-tuning), 2 to 16 |
| `--gpu-batch <N>` | 64 | GPU tuning, 1 to 64 |
| `--gpu-iters <N>` | 64 | GPU tuning, rounded up to a multiple of `--gpu-batch` |
| `--words [FILE]` | | Look for [word phrases](#word-phrases): from the built-in list, `bip39` or a file |
| `--phrase-len`, `--max-parts`, `--min-word-len`, `--max-words`, `--keep-all-words`, `--max-targets` | | Settings for [word phrases](#word-phrases) |
| `--bench [SECS]` | 5 | [Measure the speed](#speed-and-tuning) of the GPU search |
| `--tune` | | [Find the fastest](#speed-and-tuning) GPU settings |
| `--check` | | [Test the GPU's results](#checking-it-works) |
| `-h`, `--help` | | List the options |

Put patterns before `--bench`, as in `algorand-vanity -g algo --bench`. Anything directly after it is read as the number of seconds.

For scripts: the exit code is 1 if `--check` fails and 2 if the options can't be understood. Other problems are printed as `Error: ...`, but still end with exit code 0.

## Checking it works

```powershell
algorand-vanity --check
```

This takes about half a minute and runs five independent tests:

1. **Arithmetic:** over 130,000 pairs of numbers, including edge values near the field's limits, are compared with exact big-number maths.
2. **Keys:** about 280,000 GPU-made public keys are compared with the `ed25519-dalek` library.
3. **Matching:** about 260,000 patterns of 1 to 58 characters, cut from real addresses and some altered, are matched on the GPU at the start, end and anywhere, with and without look-alikes, and compared with the CPU's answer.
4. **Live searches:** start, end, anywhere and look-alike searches run for real. Every GPU match must pass the CPU's check, and the number found must be within 10% of the expected rate.
5. **Falcon-1024:** all addresses from hundreds of thousands of seeds are compared with the CPU's, and so is the list of seeds that give one.

It ends with `All checks passed` or with `CHECK FAILED` and the reason. Run it after changing the GPU code, updating your driver or moving to another card.

The GPU can't produce a wrong wallet of either kind, because every match is recalculated on the CPU before it is saved. A GPU fault would instead cause missed matches, so the program also guards against that during normal use:

- **At startup:** 8,448 GPU-made keys are compared with the CPU, and the program refuses to run if any differ. For Falcon-1024 searches, it compares about 1,900 addresses.
- **During a search:** if any GPU match fails the CPU's check, a warning is printed when the program exits.

## Speed and tuning

Measured on an RTX 5090:

| Search | Addresses per second |
|---|---|
| Start of address, with or without `-l` | 705 million |
| `--words` | 690 million |
| `-e` (end), with or without `-l` | 610 million |
| `-a` (anywhere), with or without `-l` | 590 million |
| `-f` (Falcon-1024), every kind of search | 990,000 |

The CPU is far slower: a Ryzen 7 9800X3D makes about 900,000 ordinary or 39,000 Falcon-1024 addresses per second.

The default settings were chosen on an RTX 5090. To measure them on your card, or find the best ones for it:

```powershell
algorand-vanity -g algo --bench
algorand-vanity -g algo --tune
```

`--tune` takes a few minutes and prints the fastest combination. Neither saves any addresses. Close other programs that use the GPU first, including other searches, or the result will be too low.

| Option | Default | Effect |
|---|---|---|
| `--gpu-window` | 16 | Size of the lookup table. Larger means less work per key, but the table should fit in the GPU's L2 cache (50 MB at 16). |
| `--gpu-batch` | 64 | Keys that share one expensive inversion. Higher is usually faster. |
| `--gpu-iters` | 64 | Keys per GPU thread in each launch. Lower it if the display stutters or the driver resets. |

These settings are for ordinary addresses, and make no difference with `-f`.

## Troubleshooting

| Problem | What to do |
|---|---|
| `No NVIDIA graphics driver was found` | Install the driver for your NVIDIA GPU, or search on the CPU. |
| `... is too old: GPU searches need an RTX 30 series card or newer` | Search on the CPU. |
| The first GPU search seems stuck | Wait up to a minute. The driver is [translating the GPU code](#command-line-program). |
| The GPU is much slower than expected | Something else is probably using it. Two searches at once share its speed. |
| The display stutters, or the driver resets | Lower `--gpu-iters`, or **Keys per launch** in the app. |
| `can never match there` | See [which characters an address can end with](#position-in-the-address). |
| `invalid value 'algo' for '--bench'` | Put the pattern first: `algorand-vanity -g algo --bench` |
| `the file is in use by another program` | Another search is saving to it. Choose another file with `-p`. |
| `the file exists but is not a list of saved matches` | `-p` names some other kind of file. Choose another name. |
| `GPU results failed the CPU check` | Run `--check`, update the driver, and remove any overclock. |
| A wallet shows a different, empty address | The phrase is probably for a [Falcon-1024 account](#falcon-1024-addresses) and was imported as an ordinary one. |
| ``linker `link.exe` not found`` when building | Install the [C++ build tools](#building-from-source). |
| `Node.js was not found` when building | Install [Node.js](https://nodejs.org/) and open a new terminal. |
| `this needs the NVIDIA CUDA Toolkit 12` when building | A `.cu` file was [changed](#the-gpu-code), or a `.ptx.gz` file is missing. |

## Building from source

You need:

1. **[Rust](https://rustup.rs/)**, version 1.97 or newer.
2. **The Visual Studio C++ build tools.** The Rust installer offers them. Otherwise get the [Build Tools for Visual Studio](https://visualstudio.microsoft.com/downloads/) and choose **Desktop development with C++**. They also compile the Falcon code, which is written in C.
3. **[Node.js](https://nodejs.org/)**, only for the app: version 20.19 or newer in the 20 series, or 22.12 or newer.

The first build downloads the Rust and npm packages, so it needs an internet connection.

### Building the command-line program

In the project folder:

```powershell
cargo build --release
```

This makes `target\release\algorand-vanity.exe`, a single file that needs nothing else from the project. It does not build the app.

A program built like this contains the names of folders on your computer, which can include your user name. To share it, build it like this instead, in a new PowerShell window:

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo=cargo", "--remap-path-prefix=$PWD=algorand-vanity" -join [char]0x1f
cargo build --release
```

### Building the app

```powershell
powershell -ExecutionPolicy Bypass -File build-app.ps1
```

This installs the npm packages, builds the interface and the Rust backend, and writes the installer to `target\release\bundle\nsis`. It leaves out the folder names by itself. A copy of Node.js in `.tools\node` is used if there is one.

To give the app to someone, share only the installer, never the project folder: the folder may hold your results files.

### Working on the app

Install the packages once, then start the app in development mode, where changes to the interface show up straight away:

```powershell
cd desktop
npm install
npm run tauri dev
```

`npm run typecheck` checks the TypeScript code without building anything.

## Running the tests

```powershell
cargo test --workspace
```

This runs the tests of the engine, the command-line program and the app's backend. Four more tests need a supported GPU and are left out unless you ask for them:

```powershell
cargo test --release -- --ignored --test-threads=1
```

They take about a minute. Run them while the computer has nothing else to do: `saves_one_key_per_launch` expects a certain number of matches within two seconds, so it can fail on a busy computer although nothing is wrong.

After changes to the GPU code, also run [`--check`](#checking-it-works), which is more thorough.

## Changing the code

### Where everything is

| Folder or file | Contents |
|---|---|
| `src` | The search engine (a library) and the command-line program |
| `desktop/src-tauri` | The app's backend, in Rust: running searches, wallets in memory, export, settings |
| `desktop/src` | The app's interface, in React and TypeScript |
| `vendor/falcon` | The Falcon code that Algorand uses, in C, [version 0.2.0](https://github.com/algorand/falcon), unchanged |
| `build.rs` | Compiles the Falcon code, and the GPU code if it has changed |
| `build-app.ps1` | Builds the app and its installer |

The search engine:

| File in `src` | Contents |
|---|---|
| `lib.rs` | Types that everything shares |
| `address.rs` | Addresses, checksums and recovery phrases |
| `matching.rs` | Comparing addresses with patterns, and look-alikes |
| `odds.rs` | Chances and waiting times |
| `cpu.rs` | The CPU search for both kinds of account |
| `gpu.rs`, `kernel.cu` | The GPU search for ordinary accounts |
| `falcon.rs` | Falcon-1024 keys and addresses on the CPU |
| `falcon_gpu.rs`, `falcon.cu` | The GPU search for Falcon-1024 accounts |
| `common.cu` | GPU code that both searches use |
| `kernel.ptx.gz`, `falcon.ptx.gz` | The compiled GPU code |
| `words.rs`, `words.txt` | Word phrases, and the built-in list of 9,894 words |
| `search.rs` | A search that runs in the background, for the app |
| `results.rs` | The results file |
| `secret.rs` | A text type for recovery phrases, which is wiped from memory after use |
| `diagnostics.rs` | `--check`, `--bench` and `--tune` |
| `main.rs`, `tui.rs` | The command-line program and its screen |

The app's backend:

| File in `desktop/src-tauri/src` | Contents |
|---|---|
| `lib.rs` | Starting and closing the app |
| `commands.rs` | Everything the interface can ask for, and the dialogs that ask first |
| `query.rs` | Turns the form into a search, or says what is wrong with it |
| `controller.rs` | Runs a search and reports on it |
| `bench.rs` | The tests on the GPU page |
| `vault.rs` | The wallets found, in memory |
| `export.rs` | Writing files |
| `model.rs` | The data the interface sees, mirrored in `desktop/src/lib/types.ts` |
| `state.rs`, `store.rs` | Settings and history |
| `system.rs` | Keeping the computer awake, and the title bar's color |

### The GPU code

The programs contain the GPU code in compiled form, `src/kernel.ptx.gz` and `src/falcon.ptx.gz`, which work on every supported card and with all settings. Keep those files with the source code.

Each one stores a fingerprint of the source code it was made from. If you change a `.cu` file, the fingerprint no longer fits, and the next build makes the file again. Only that needs the [CUDA Toolkit 12](https://developer.nvidia.com/cuda-downloads).

### The app's web view

WebView2 is updated by Windows, separately from the app. By default it contacts `substrate.office.com` for the name and picture of the Windows account, and only `msForceOneAuthWAM` and `msOneAuthWAM` together (`additionalBrowserArgs` in `tauri.conf.json`) turn that off. Tested with version 159. To check a newer one, look at the connections of `msedgewebview2.exe` in Resource Monitor while the app runs.

## Technical overview

A vanity search is trial and error: make a random account, look at its address, throw it away and try again. The address depends on the secret seed through hash functions and elliptic curve arithmetic that can't be run backwards, so there is no shortcut to a chosen address. What can be improved is the cost of one try, and that is what most of the engine is about.

```text
 Command-line program                    Desktop app
 main.rs, tui.rs                         React page in WebView2
        |                                     |  commands and events
        |                                backend: commands.rs, query.rs, controller.rs
        |                                     |
        |                                search.rs (background search)
        |                                     |
        +------------------+------------------+
                           |
              one of three search engines
        cpu.rs    gpu.rs + kernel.cu    falcon_gpu.rs + falcon.cu
                           |
           every match is recalculated on the CPU
                           |
        +------------------+------------------+
        |                                     |
 results.rs                              vault.rs (memory only)
 saved to disk at once                        |  when you export
                                         export.rs, results.rs
```

Both programs use the engine as a library and run it in their own process. The app does not start the command-line program.

## From seed to address

A 25-word recovery phrase is another way to write a 32-byte seed. Its 256 bits are split into 24 groups of 11 bits, each the number of a word in the BIP-39 English list. The 25th word is a checksum from the SHA-512/256 hash of the seed.

For an ordinary account:

1. The seed is hashed with SHA-512. The first half of the result, with a few bits fixed, is the private scalar.
2. The scalar times the Ed25519 base point is the public key, 32 bytes long.
3. The last 4 bytes of the public key's SHA-512/256 hash are the checksum.
4. The address is the public key and the checksum in base32: 36 bytes, or 58 characters.

Two facts about this are useful for searching:

- **The first characters come straight from the public key**, 5 bits each. So text at the start can be compared without the checksum or the base32 text.
- **The last character holds only 3 bits.** That is why it is always one of `A E I M Q U Y 4`.

## The GPU search

`gpu.rs` runs one kernel over and over. One launch checks about 16.8 million keys on an RTX 5090, about 40 times per second. For each key:

1. **Seed.** The CPU draws 24 new random bytes for each launch. Every key in it adds its own 8-byte counter.
2. **Private scalar.** The seed is hashed with SHA-512.
3. **Public key.** The usual double-and-add method needs about 250 point doublings. Instead, a table made at startup holds every multiple that is needed: the scalar is cut into 16 signed digits of 16 bits, and each one selects a point to add. The table has 16 × 32,769 points of 96 bytes, about 50 MB. Signed digits halve its size, because a negative point costs nothing extra.
4. **Batch inversion.** The result has to be divided by its Z coordinate, and a modular inversion is about as slow as 265 multiplications. With Montgomery's trick, 64 keys share one inversion, for three more multiplications each. For text at the start, only the y coordinate is needed, so x is never worked out.
5. **Compare.** See [Matching](#matching).
6. **Report.** The GPU returns only the counters of keys that match. The CPU makes each of those keys again from its seed with `ed25519-dalek`, builds the address and compares it with the pattern. Only then does it count as a match.

**Field arithmetic.** Numbers modulo 2^255 − 19 are kept in eight 32-bit limbs and multiplied with the GPU's multiply-add-with-carry instructions. Between steps they only have to stay below 2^256, because 2^256 leaves the remainder 38, which makes the reduction cheap. The exact value is only worked out at the end.

**Settings as constants.** The window, batch size and number of windows are written into the GPU code as it is loaded, so the driver can unroll loops and drop unused code for exactly those values. That is why new settings mean a longer first start.

**Size of a launch.** A block has 128 threads. The number of blocks, about 2,048, is rounded to what the GPU runs at once, so that no part of it is idle at the end of a launch.

## Matching

Which method is used depends on the search:

| Search | Method |
|---|---|
| Text at the start | The first 60 bits of the key are compared with a mask and a value for each pattern. The CPU checks anything beyond 12 characters. |
| Word phrases, and look-alikes at the start | The first bits of the key are looked up in a hash table of all phrases or spellings. |
| Text at the end or anywhere | The GPU builds the whole address with its checksum, and compares 12 characters at a time. |

**The hash table** makes the time per key nearly independent of the number of phrases. An entry is the first 12 or fewer letters of a phrase as a 60-bit number, and its place comes from multiplying that by a constant. At least half of the table stays empty, so nearly every lookup ends at once. For the default 3 million phrases, it takes 67 MB.

**The odds** that the programs show are exact, including the last character's 3 bits and the number of places where a pattern fits. With a chance of *p* per address, the progress bar after *n* addresses is 1 − (1 − *p*)^*n*.

**A prefix and a suffix together**, in the app, are searched for by the more useful end on the GPU, and the CPU checks the other end of each hit.

## The Falcon-1024 search

A Falcon-1024 account is made from the same kind of 32-byte seed, but in other steps:

1. The seed is hashed, and SHAKE256 turns the result into two random polynomials *f* and *g* with 1,024 small coefficients.
2. They have to be short enough by two measures, and *f* must have an inverse. About 1 seed in 17 passes all tests at the first attempt.
3. The public key is *h* = *g* / *f* modulo 12,289, stored in 1,793 bytes.
4. The address is a SHA-512/256 hash of the public key and a salt byte. The salt is the lowest one for which the address is not also a valid Ed25519 public key, so nobody can hold an ordinary key for it.

Two shortcuts make the search fast:

- **Only the first attempt per seed.** The real key generator draws new polynomials from the same seed until a pair passes. For a search, a new seed is as good as another attempt, and simpler to run on a GPU.
- **The private key is left for the end.** Its other half, the solution of the NTRU equation, takes the longest to work out and makes no difference to the address.

When an address matches, the CPU makes the whole key from its seed with the Falcon code that Algorand uses, and the address has to be the same. For about 1 in 11 seeds the equation has no solution. The key generator then moves on to other polynomials, which give another address, so the match is discarded.

**On the GPU**, four kernels run one after the other, and each passes on a list of the seeds that are left. That way, no thread waits while others finish work that its own seed no longer needs:

| Kernel | Work | Passes |
|---|---|---|
| `falcon_draw` | Draws *f* and *g* | About half |
| `falcon_norm` | Checks the second length with a Fourier transform | 1 in 8 |
| `falcon_public` | Computes the public key with number-theoretic transforms | Nearly all |
| `falcon_search` | Makes the address and compares it | Matches |

Three CPU threads confirm the matches.

## The CPU search

Each thread draws a new random seed for every key. For ordinary accounts, it makes the key with `ed25519-dalek`, builds the address and compares it with every pattern, which is why each pattern makes a CPU search slower.

For Falcon-1024 accounts, it works on 8 seeds at a time, with AVX-512 or AVX2 instructions if the processor has them. The shortcuts are the same as on the GPU, and matches are confirmed in the same way.

In the app, the search threads run at a lower priority, so that the computer stays usable.

## Saving results

`results.rs` treats the file as a list that only grows. It checks the file when a search starts, before any work is done. After that, each save writes the new lines over the closing bracket and adds a new one, so saving takes the same time however long the list is. Every save is flushed to the disk before it counts as done.

The file stays open during a search, in a way that lets other programs read it but not write to it. A file that isn't a list of matches is never changed.

## Inside the desktop app

The app is made with [Tauri 2](https://tauri.app/): a Rust program with a web page as its window. The page only shows things. It has no access to files, dialogs or the network, and can only call the commands in `commands.rs`.

- **Phrases stay in the backend.** When a wallet is found, the page gets its address, never its phrase. It receives a phrase only after you agree in a Windows dialog, which the backend opens, so the page can't skip that step.
- **Searches don't wait for the page.** A thread of its own reads the search's counter every 50 milliseconds and updates the page four times a second.
- **The GPU stays ready.** It is kept prepared between searches, so the next one starts at once.
- **If the page fails**, it can be reloaded without losing wallets or stopping the search, because both are in the backend.
- **One search or GPU test runs at a time**, and the app opens only one window.

## Security

**Random numbers.** Seeds come from the `rand` library's ChaCha12 generator, which gets its starting value from Windows.

**Seeds in GPU searches.** Of the 32 bytes, 24 are random and 8 are a counter that starts at zero. This has two visible effects:

- 192 random bits are left. That is still far beyond what anyone could guess, and more than the roughly 128-bit strength of Ed25519 itself.
- The counter stays small, so the last bytes of the seed are zero. The BIP-39 word for zero is `abandon`, so words 21 to 24 of these phrases are always `abandon` with the default settings.

**One key per launch.** All keys of a launch share their 24 random bytes, so whoever has one phrase could find the others by trying out counters. Therefore at most one key of each launch is kept: the one with the rarest pattern. This only reduces the number of matches for short patterns.

**What is protected.** Recovery phrases are wiped from memory when they are no longer needed, and never appear in error messages or logs. The command-line program doesn't show them on the screen, except as the last resort when a match can't be saved anywhere.

**What isn't.** Files with phrases are not encrypted. No program can protect phrases from malware on the same computer. For an account that will hold a lot, make the address on a computer you trust and that is offline, or use a hardware wallet instead. The code has not been independently audited.

## Limits

| What | Limit |
|---|---|
| Length of a pattern | 58 characters |
| Patterns on the GPU | 256 |
| Patterns on the CPU | No fixed limit in the command-line program, 2,000 in the app. Each one makes the search slower. |
| Letters in a word phrase | 1 to 40, but the shortest ones are refused because they match too often |
| CPU threads | 128 |
| GPUs | One, the first that CUDA lists |
| Matches found in one GPU launch | 1,024, of which at most one is saved |
| Addresses to find, in the app | 1 to 1,000, or no limit |
| Wallets in the app's memory | 10,000. The search then stops and asks you to export them. |
| Searches in the app's history | 200 |

## License

Licensed under the GNU General Public License v3.0. See [LICENSE](LICENSE). The Falcon code in `vendor/falcon` is by the Falcon Project and has its own [MIT license](vendor/falcon/LICENSE).
