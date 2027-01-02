# aui type

```sh
aui type e2 'some text'
aui type e2 --clear 'another text'
printf '%s' "$text" | aui type e2 -
```

Writes into a field, in any language. The text goes through standard input to the program below, so it is not in the list
of processes, unless you have put it into the call of `aui`.

- On a device, the field is tapped first, which opens the keyboard.
- On iOS, text that is not plain ASCII is pasted. That uses the clipboard of the simulator, and with a shared clipboard
  also that of the Mac.
- It does not press return: `aui key return`.

## Arguments and options

{{options}}
