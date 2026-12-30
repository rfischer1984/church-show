# Church Show for Windows

For 64-bit Intel/AMD Windows 10 and 11, use **Setup.exe**. It installs Church Show
for your Windows account, adds desktop and Start menu shortcuts, and installs
Microsoft Edge WebView2 Runtime if it is missing. That download needs internet.
If WebView2 is already installed, setup works offline.

The **MSI** is an alternative installer for the same app. Install WebView2 first
or use Setup.exe. You only need one installer. Both formats share the same
installation, product identity and uninstaller.

To uninstall, use **Windows Settings → Apps → Church Show alpha → Uninstall**. Your projects, presentations,
media, Bible versions, settings and logs stay on the computer. The shared
Microsoft runtime stays installed because other apps may use it.

The **portable ZIP** is also available. Extract the entire folder and run
**Church Show.exe**. Keep **WebView2Loader.dll** beside it. Portable copies do not
create an uninstaller, and they are separate from an installed copy.

To move everything from another computer, choose **Back Up Everything…** there and
**Restore from Backup…** on this one. The backup includes pictures and videos.
Restoring replaces the services, playlists and settings on this computer and, if
you're signed in to a sync server, on your other computers.

NDI output needs the NDI runtime separately. Normal slide output does not.

These alpha builds are unsigned. The packaging script checks their structure and
file contents on a Mac. It doesn't install or run them.

## Build the installers on a Mac

Run `zsh tools/package-windows-installers.sh`. It builds the Windows app, portable
ZIP, MSI and self-contained Setup.exe. `--skip-app-build` reuses the portable
payload already built for the version in Cargo.toml.

Build dependencies live in `.build-tools`: Micromamba, conda-forge msitools and
LLVM's Windows resource tools. Zig uses the existing private toolchain. The
build script downloads Microsoft's official Evergreen bootstrapper. None of
these build tools is installed on the Windows user's computer.

Artifacts are under `dist/windows/`, with SHA-256 sums and an installer manifest.
The verifier checks every archived file, executable architecture, shared MSI,
per-user registry/keypaths, shortcuts, uninstall target, and upgrade scheduling.
It does not replace a Windows install/uninstall test.

Quiet install:

```powershell
.\Church-Show-0.18.0-alpha-windows-x64-Setup.exe /quiet
# Or, after installing WebView2:
msiexec.exe /i .\Church-Show-0.18.0-alpha-windows-x64.msi /qn /norestart
```

Installer diagnostics from Setup.exe go to
`%LOCALAPPDATA%\Church Show\Logs\setup.log` when MSI installation begins. For
MSI-specific deployment diagnostics, add `/L*V setup.log` to the msiexec command.
The app's own log is in that folder as `present.log`.
With "Keep a service log" on (Settings, General), each day you present has a `Service log <date>.txt` there too.
