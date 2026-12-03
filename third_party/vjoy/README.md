# vJoy 2.2.2 (BrunnerInnovation), unchanged

Files taken from the official installer `vJoySetup_v2.2.2.0_Win10_Win11.exe`
(https://github.com/BrunnerInnovation/vJoy/releases/tag/v2.2.2.0), after installation:

- `driver/`: driver package from the Windows driver store (`vjoy.inf`, `vJoy.cat`,
  `vjoy.sys`, `hidkmdf.sys`), attestation-signed by Microsoft. Do not modify: the
  catalog signature covers every file.
- `x64/`: contents of `C:\Program Files\vJoy\x64` (vJoyInterface.dll, vJoyConfig.exe,
  vJoyConf.exe, monitor and feeder tools, and the Microsoft Visual C++ runtime DLLs they need).

License: MIT (see LICENSE.txt). The application installs this package itself
(src/vjoypkg.rs) instead of running the vJoy installer.
