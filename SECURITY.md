# Security

Please don't report security problems in public issues.

Report them privately through GitHub instead: on the
[Security tab](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager/security) choose **Report a vulnerability**.
Include the ArchasFileManager version (Settings › About), your Windows version and the steps to reproduce.
You'll get an answer within a few days, and a fix in a release as soon as possible.

Only the latest release is supported.

## Official downloads

Build ArchasFileManager from source or download Windows artifacts from this fork's GitHub Actions workflow (`build-windows.yml`). Every packaged build includes SHA-256 checksums.

## What ArchasFileManager does that matters for security

- It sends no telemetry.
- It changes the system only for what you turn on or install, and
  [What ArchasFileManager changes on your system](docs/system-changes.md) lists all of it: the folder handler
  for your account ("Open folders in ArchasFileManager", backed up first and put back when you turn it off or
  run `arke --restore-explorer`), and with administrator approval its COM class for all users, the
  search service, and what an all-users install writes.
- It contacts GitHub about once an hour to check for updates. With "Update automatically" on (the
  default) a new version downloads in the background and goes in when ArchasFileManager isn't in use; turned
  off, only when you say so. ArchasFileManager installs only downloads signed with its own key.
- The context menu extensions of other programs run in a separate `--shell-host` process, not in
  Arke. Opening a file goes through Windows (`ShellExecuteEx`) from ArchasFileManager's own process, which can
  load other programs' extensions there.
- The optional search service runs as a Windows service with administrator rights. It reads the
  file system's master file table and change journal, never file contents, and answers only the
  user who is signed in, over a local named pipe.
- Passwords for SFTP and WebDAV locations are stored in Windows Credential Manager, and only
  when you tick "Remember". SFTP host keys are checked against `%APPDATA%\Arke\known_hosts`.
- Releases come with a SHA-256 checksum. The builds aren't code-signed yet.
