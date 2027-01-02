# aui: what holds for all commands

## Numbers

- A control has a number, such as `e4`, in the latest output of your session. It keeps the number as long as it is
  there. A number is never given to another control, also not after the first one is gone.
- `aui` never clicks at a remembered place. It looks for the control again right before the action. If it is gone, not
  the only one like it, or the app is another one, nothing is sent and the exit code is 1: `aui view` has new numbers.
- Equal controls, such as `Delete` in each row, are told apart by the last text before them that is there only once.

## Lines

```text
[aui] desktop:w-4821 "Notes" "All notes"
e1 [button] "New"
e2 [textfield] "Title" value="Shopping" (focused)
[statictext] "3 notes"
sheet Save?:
e3 [button] "Discard"
```

- After the number come the kind, the label, the value and states. Kinds are those of the platform. A line without a
  number is only text.
- `sheet Save?:` starts a menu, sheet, popover or alert above the window. On a device, such lines name the region.
- `value=(hidden)` is a password field. On the Linux desktop, apps do not say which field is one, so its text shows.
- `INCOMPLETE` means that something was not read: a long table, or an app that answers slowly. What is missing in the
  output may still be there.

## Targets

- `desktop:ID` is one window, `ios:ID` a simulator, `android:ID` an emulator or a device. Real iPhones are left out.
- Nothing is chosen for you. A window that was closed and opened again is another target.
- `agent-desktop` 1.4 is needed for the desktop, `sim-use` 0.16 for devices. Each works without the other. Other
  versions are used, too, but `aui status` says that they are not tested.
- The desktop of a Mac needs Accessibility, and Screen Recording for pictures, for the app that runs the terminal.
  Devices need neither. Android needs `sim-use android init --device ID` once, which installs an app on the device.
- AUI_AGENT_DESKTOP and AUI_SIM_USE name other files of the two programs.

## Handoffs

- While a handoff of a target is open, every session that wants to operate it gets exit code 75. Looking still works.
  This holds only for `aui`, not for the programs below.
- Answers are kept for 7 days and can be read again.

## Sessions and files

- The session is that of `ash`: `--session`, else the variable ASH_SESSION, else the session of Claude Code, else the
  repository, else the directory. Each has its own target and numbers.
- State is in `~/.local/state/aui`, or in `aui` below XDG_STATE_HOME, or in AUI_STATE_DIR, a whole path. It holds texts of
  the apps. Only you can read it, and a session is forgotten after 30 days.

## Output

- `--json` prints one object: `schema`, `ok`, `command`, `data`, `truncated`, `next`, `error`. `error` has `code`,
  `message`, `delivery`, `retry` and `backend`, the answer of the program below.
- `error.code` with exit code 1: `refresh_view`, `needs_headed`, `unsupported`, `check_effect`, `handoff_closed`; with
  125: `usage`, `unavailable`, `grant_permission`, `choose_target`, `internal`; with 124: `timeout`; with 75: `wait_human`.
- `retry` is `safe` if nothing has reached the app, else `unsafe`.

Exit codes: 0 done or accepted; 1 not done, or nobody knows; 10 rejected by the person; 75 a person has the target;
124 the program below did not answer in time; 125 a wrong call, no target, no permission, or a program that is missing.
