# Security

## Report a problem
Please do not open a public issue. Use
[a private report](https://github.com/devgalib/halcyon/security/advisories/new) instead. Only the maintainers can read it.

Helpful: the version, your system, steps to repeat it, and what an attacker could do.
This is a volunteer project. We try to answer within a week, and we tell you when a fix is out.

## Supported versions
Only the newest release gets fixes.

## What matters most
- Anything inside Android that reaches files or programs of the PC outside the shared folder
- Android image or app files that make Halcyon write where it should not
- Downloads that are accepted although their checksum is wrong
- Local sockets and ports that other users of the PC can use

## Good to know
- Halcyon's Android images are Google's **test builds** ("userdebug"). Programs inside Android can get full rights
  *inside Android*. Do not keep bank or other sensitive accounts there.
- An image that you add yourself runs without Android's verified boot.
- The virtual machine programs (crosvm, QEMU) and Android have their own security teams. Please report problems in
  them there.
