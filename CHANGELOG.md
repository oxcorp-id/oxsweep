# Changes

## 0.1.3

- Document contribution, security reporting, support and branding for oxsweep.
- Refuse to delete folders that contain the home directory, such as `C:\Users` or `/home`.
- Say that the Trash must be emptied before its space is free, instead of reporting it as freed.
- Count hard links once on Windows too, so pnpm and Cargo folders are no longer oversized.
