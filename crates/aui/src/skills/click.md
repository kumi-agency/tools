# aui click

```sh
aui click e4
```

Clicks on the desktop, taps on a device, waits until the screen is still, at most 2.5 seconds, and prints the changes.

- On the desktop, neither the pointer moves nor does the window come to the front. Buttons that open a menu or a dialog
  are often refused for that reason: `this needs --headed`. Ask the person, or hand it over.
- `delivered` means that the change was read back, `unverified` that the click was sent and nobody knows more.
- `the screen is another one` is followed by the whole new screen.

## Arguments and options

{{options}}
