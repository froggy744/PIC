# Install and test an ARM64 build in the Debian 13 VM

The VM `PIC-Debian13` runs in UTM on the owner's M1 Mac. An agent on the Fedora
PC reaches both over ssh. Background and results: #334. To make the package, see
[linux.md](linux.md#arm64-deb-for-debian-13).

Addresses, user names and the key are in `~/.config/pic-test/ssh_config` on that
PC. This repository is public: keep them there, and out of commits and issues.
If that file is missing, ask the owner.

Run everything from the repository root, in bash:

```sh
mac() { ssh -F ~/.config/pic-test/ssh_config pic-mac "$@"; }
vm()  { ssh -F ~/.config/pic-test/ssh_config pic-vm "$@"; }
```

## 1. Connect

```sh
mac 'nohup caffeinate -i -t 3600 >/dev/null 2>&1 &'   # awake for an hour; on battery it sleeps after 12 idle minutes
vm true || mac 'open -a UTM; sleep 6; open "utm://start?name=PIC-Debian13"'
for i in $(seq 20); do vm true 2>/dev/null && break; sleep 3; done
vm 'cat /etc/debian_version; dpkg-query -W pic-rs; pgrep -a pic-rs'
```

Done when the last command names Debian 13 and the installed version.

- No answer from the Mac: it is asleep, or its address changed. Ask the owner,
  then correct `HostName` in the file above.
- `utmctl` fails over ssh (error -1743); the `utm://` link works, while the owner
  is logged in on the Mac.
- `pgrep` shows a PIC: the owner is using it. Ask them to close it before step 2.

## 2. Install

```sh
DEB=dist/vX.Y.Z-packages/pic-rs_X.Y.Z-1_arm64.deb
vm 'mkdir -p ~/test; cp -a ~/.local/share/pic-rs ~/test/library-before-$(date +%F-%H%M)'
vm "cat > ~/test/${DEB##*/}" < "$DEB"
sha256sum "$DEB"; vm "sha256sum ~/test/${DEB##*/}"
vm "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y ~/test/${DEB##*/} 2>&1 | tail -3; dpkg-query -W pic-rs; dpkg --verify pic-rs && echo intact"
```

Done when the two checksums match and it prints the new version and `intact`.
The version must be higher than the installed one.

## 3. Test

```sh
vm 'cd ~/pic-test && bash run.sh smoke smoke.sh @01_Alpine_Lake.jpg'
vm 'cat ~/pic-test/out/smoke-edit-after.png' > /tmp/smoke.png
```

25 seconds: a photo opens, Exposure makes it brighter, the library shows its
counts. Done when the brightness rises, `All Photos` has the count the library
had before the install, every problem it lists is explained, and you have looked
at the screenshots (`smoke-viewer`, `-edit-before`, `-edit-after`, `-library`).

`run.sh` starts PIC on a private, invisible desktop with a copy of the library
and silent sound, so the owner's screen and library stay untouched. Write a
script per feature like `smoke.sh`, starting with `. $T0/lib.sh`, which explains
`r` (mouse and keys), `ui` (buttons and sliders by name) and `shot`. Set `T=`
when it needs more than 55 seconds.

- Coordinates are pixels of the 1440x900 screenshot: take one first.
- `ui click` on a list row or a switch says "clicked" without effect; use
  `r at X Y` and `r click`.
- PIC opens on the page it was left on, so go to the page you need first.
- Trace lines are in `out/NAME.log`; `PICASA_TRACE` is on.
- The VM has OpenGL 2.1 only: editing runs on the processor, Cover Flow shows the
  grid, and 4K video drops frames. Those are limits of the VM.
- No webcam, and nothing here proves speed on a real ARM computer.

The helpers have a copy in `~/.config/pic-test/vm` on the PC. For a new VM:
`tar -C ~/.config/pic-test/vm -cf - . | vm 'mkdir -p ~/pic-test; tar -C ~/pic-test -xf -'`.

## 4. Finish

Report what was tested, what was not, and the package's sha256. Post on #334 only
when the owner asks. Leave the VM running and the login keys in place (owner).
