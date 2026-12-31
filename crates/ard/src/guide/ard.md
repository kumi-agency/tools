
`ard` reads code, history, documents and long logs. After a change, take `ard diff`, not `git diff` or `jj diff`: a
rename is one line there, however many places it touches.

```sh
ard symbol NAME                       # functions and types, whole
ard symbol src/a.py:41 b.py::test_x   # those that a failure names, by line or test
ard search 'a|b' src -W               # matches, with the functions around them
ard read a.py:10-40 b.py              # several places at once
ard outline [FILE]                    # what there is; SQL, CSV, XML, too
ard log a.py NAME                     # commits that changed it; as it was: ard read HEAD~3:a.py
ard diff && ard @lib diff             # what changed, here or in another repo
```
