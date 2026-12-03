# x360wheel-ffb

The Microsoft Xbox 360 Wireless Racing Wheel (WRW01) has a real force feedback motor, but on Windows the official driver only uses it for rumble. This program gets it back: it talks to the wheel directly through the Xbox 360 wireless receiver for PC, shows games a virtual wheel, and sends the effects the game asks for back to the real wheel.

**This is experimental.** It has been tested on one wheel, on Windows 10, with LibreCorsa and joy.cpl, and that's about it. Expect rough edges, and expect to spend some time in the Settings tab: the default force feedback values are a starting point, not a tuned setup, and you will probably have to adjust strength, smoothing, auto-centering and the per-effect gains to get something that feels right in your game. If you find settings that work well for a game, please share them.

## What you need

- The wheel **with its power supply**. On batteries there is no force feedback.
- The Xbox 360 wireless receiver for Windows (USB `045E:0719`). I haven't tried any clone receiver.
- 64-bit Windows. Only tested on Windows 10.
- Rust (`cargo`) to build it.

## Build and run

```
cargo build --release
target\release\x360wheel-ffb.exe
```

The interface is in English by default. French can be picked in Settings → Application.

## First-time setup

Everything happens in the Home tab, in the order shown there.

**1. The receiver.** It has to move from the Windows Xbox driver to the WinUSB driver, otherwise the program can't talk to it. The "Install the WinUSB driver" button uses the WinUSB driver that ships with Windows: nothing is downloaded and no certificate is added. If the program can't open the receiver right after that, unplug it and plug it back in. Zadig is still offered as a fallback.

While WinUSB is on the receiver, Xbox 360 wireless controllers stop working normally. "Restore the Microsoft driver" puts everything back.

**2. The wheel games see.** Two options:

- **vJoy**: a generic wheel, nothing special to set up. This is the default. vJoy 2.2.2 ships with the program (driver signed by Microsoft, original files in `third_party/vjoy`) and installs in one click, without its wizard. The program uses vJoy devices 11 to 14, one per wheel, and leaves vJoy 1 to 10 alone for other software. Games don't know its rotation, so set it in the game.
- **Virtual Logitech G920**: the wheel shows up as a G920, which a lot of games recognize on their own, and reports its real 270° rotation. It's newer and has seen even less testing. It needs the WinUHid driver, which you have to build yourself (`tools/build-winuhid.ps1`, Visual Studio and the WDK), Windows test mode to install it, and the program has to run as administrator. The buttons to turn test mode on and off are in the app.

The choice is per profile, so you can use vJoy for one game and the G920 for another.

**3. The wheel.** Press the Guide button to turn it on, then move it a bit: it only reports when something changes.

## Tuning

The other tabs:

- **Activity**: wheel angle, pedals, buttons, the force being sent and the effects the game requests, live. Useful to see what a game actually does.
- **Settings**: maximum and minimum force, smoothing, auto-centering, which effects are passed through and how strong each one is, optional rumble to reinforce some effects, rotation, steering curve, pedals, button order. Changes apply immediately, no restart needed.
- **Effect tests**: feel each effect without starting a game.
- **Profiles**: one set of settings per game.
- **Log**: connections, errors and actions. Also written to `%LOCALAPPDATA%\x360wheel-ffb\journal.log`.

Settings are stored in `%APPDATA%\x360wheel-ffb\config.toml`.

The wheel really turns, so keep your hands on it when testing. Every effect is sent with a limited duration (about 4.5 s) and the program keeps renewing it while it runs: if it crashes, the wheel stops by itself. On exit, the force is set back to zero and auto-centering is restored.

## Protocol notes

The starting point was the notes from the Linux project [X360TrueWireless](https://github.com/NewAbbreviations950/X360TrueWireless/blob/main/docs/protocol.md). No code was taken from it, only the protocol it describes. What follows was measured on my wheel and doesn't always match those notes:

- The player LED command (`00 00 08 46+slot`) is required: without it the wheel sends almost nothing. The presence request `08 00 0f c0` makes the wheel reconnect and lose its player number, so it's better to avoid it and detect the wheel from its traffic.
- State reports look like `00 01 00 X0 .. 02 …`, and byte 3 changes during force feedback (f0, 80, a0). Angle in bytes 10-11 (signed), brake in byte 8, throttle in byte 9, buttons in bytes 6-7.
- An effect started with duration `ff` lasts about 4.5 s. To keep it going it has to be stopped (`0b 04`) and started again (`0b 08`); starting it again alone doesn't reset the timer.
- Auto-centering: `00 00 0b 10` turns it off, `00 00 0b 20` turns it back on. Global gain: `00 00 0b 7f`.
- Rumble: `00 01 0f c0 00 AA GG`, AA for the high-frequency motor, GG for the low one.
- vJoy 2.2.2 passes the force as a signed 16-bit value without sign extension: −2500 arrives as 63036. In DirectInput, a negative constant force pulls to the right.

Details on the virtual G920 (descriptor, PID effects, HID++) are in `docs/virtual-g920.md` (in French for now).

## The Python prototype

The first bridge, written in Python, is still here (`x360wheel_bridge.py`, with `pip install -r requirements.txt`). It only supports vJoy and is configured from the command line (`--help`). The scripts in `experiments/` are the ones used to work out the protocol.

## Still to do

- Check in real games the direction and strength of condition effects (spring, damper, friction, inertia).
- Confirm the order of a few buttons on the virtual G920 (View/Menu, LS/RS) with a game that shows its G920 layout.
- Better default force feedback settings, ideally per game, based on feedback.
- Pick the profile automatically based on the running game.

## License

Not decided yet. Part of the virtual G920 code comes from SteeringWheelEmulator, which has a non-commercial license, and that will have to be taken into account. vJoy, WinUHid and the code derived from OpenFFBoard are MIT. Details in `NOTICE.md` (in French).
