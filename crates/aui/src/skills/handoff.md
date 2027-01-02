# aui handoff

```sh
aui handoff 'The save button is new: does it fit in a narrow window?'
aui wait
```

Asks a person to try the target and to accept or reject it, and returns at once. On a Mac, the window comes to the front
and a dialog shows the question, with a field for a comment and the buttons Pass, Reject and Later. Elsewhere, and after
Later, the person answers in a terminal: `aui pass` or `aui reject 'what is wrong'`.

- Say what to try and what should happen, in the language of the person. They see only this text.
- Until the answer, no session can operate the target. `aui cancel ID` takes the question back.
- A target has one open handoff at most.

## Arguments and options

{{options}}
