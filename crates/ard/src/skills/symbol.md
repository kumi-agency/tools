# ard symbol

```sh
ard symbol open_file                # in all source files below this directory
ard symbol src/net connect listen   # in one directory, for two names
ard symbol connect src/net          # the path can also come last
ard symbol src/a.rs open_file       # in one file
ard symbol src/a.rs Reader::close   # a member of a type; Reader.close works, too
ard symbol src/a.rs open_file -N    # only the code, without line numbers
ard symbol README.md Installing     # a section of a document
ard symbol ci.yml 'jobs.test.steps[1]'   # a part of a file with data
ard symbol schema.sql users         # a table, a view or a function in SQL
ard symbol infra var.region         # a block of Terraform, by its reference
ard symbol data.csv name price      # these columns of all rows
ard symbol data.csv kind=new name   # the names in the rows whose kind is new
ard symbol data.csv:57              # the row in line 57, as 'column: value'
ard symbol HEAD~3:src/a.rs open_file     # as it was three commits ago
ard symbol src/a.rs:41 src/b.rs:9:5      # the functions around these lines
ard symbol tests/a.py::test_x            # a test as pytest names it
```

The first of several arguments is the path if there is such a file or directory, or else
the last one. If a directory at the end is also the name of a symbol, it is taken for the
name, and a note gives the command that looks in the directory. If the path is a name all the
same, put `.` before the names.

## Names

- In code, NAME is a name such as `open`, or any end of a qualified one such as
  `Reader::open`, with `::` or `.`. `::open` is only the outermost one.
- If several symbols have the name, they are listed and the exit code is 3. Take a longer
  name from the list, or add `--line N` with a line inside the one you want. The list has 20
  at a time (`ARD_MAX_MATCHES`), and `next:` goes on.
- A type wins over its constructors, `impl` blocks and extensions, and a definition over its
  declarations, whose lines are given below it.
- If none has it, the parts of long functions that `ard outline` marks `block` are
  searched, such as `LazyColumn`. If that finds nothing either, the exit code is 1, and
  similar names are given, or the search for the word if it is in the source files. In a
  directory, a block that is a method call, as in `a.b()`, is only found in Kotlin, Swift,
  JavaScript, TypeScript, C# and Ruby.
- In a Markdown file, NAME is a heading, or how it starts: `2.3` for `2.3 Names`.
  `Setup::Linux` is the one below `Setup`. Case and markup such as backticks do not matter.
  The title of the document is not part of the names below it. In a directory, NAME has to be
  the whole heading, and symbols in code come first.
- In SQL, `ard symbol users` finds `CREATE TABLE app."Users"` as well: case does not matter, and neither do
  quotes. `see also:` gives the `ALTER TABLE` and the rows of that table, also in other files. If code has the
  name, too, the code is printed, and `see also:` gives the place in SQL.
- Protobuf, GraphQL, Terraform, Dockerfiles and Makefiles come after code in the same way. In Terraform, NAME
  is written like a reference: `aws_vpc.this`, `var.region`.
- In XML, NAME is a path of elements or its end, and the `name`, `id`, `key`, `Include` or `artifactId` of an
  element can stand for it: `ard symbol pom.xml dependencies.junit`, `ard symbol strings.xml app_name`.
- In a JSON, YAML, TOML, `.ini`, `.properties` or `.env` file, NAME is a key or a path such as `jobs.test.steps[2]`, or
  its end. A whole path wins over the end of a longer one. Items are numbered from 0, and go
  by their name, title or id as well, as in `ard symbol Cargo.lock serde.version`. A key with
  slashes goes by its end, too: `ard symbol package-lock.json lodash`. Paths of `jq` and
  JSONPath work: `.jobs.test`, `$.jobs.test`, `.scripts["build:prod"]`. In YAML with several
  documents and in JSON Lines, `[1]::spec` is in the second one. Directories are not searched
  for keys and elements.

## Columns and rows

In a CSV or TSV file, the names are columns and conditions, in any order:

- `ard symbol data.csv name price`: the columns side by side, a tab between the values, after the number of
  the line that the row starts in. `next:` goes on with `--skip`.
- `kind=new` takes the rows with exactly this value, or an empty one for `kind=`. Conditions on several columns
  all have to hold; of `id=1 id=2`, one is enough. `[0]` is the first row.
- Without a column, all of them are printed, and a single row as one line for each column.
- `c3` is the third column. The case of a name does not matter.
- Line breaks and tabs in a value are printed as `\n` and `\t`. In a row over the line limit, long
  values are cut in the middle, and the last line gives the command for the first such row.
- For anything more, such as sums, sorting or joins, use a script, sqlite3 or DuckDB.

## Lines

`src/a.rs:40` stands for the function or type that holds line 40, or the section in Markdown.
A column after it, as compilers and tests print it, makes no difference. Give all places of an
error message at once, also several of one file as `src/a.rs:40,80`: what holds more than one
of them is printed once.

- Of a function of 100 lines or more, only the `block` around the line is printed, or else
  20 lines on each side of it.
- The names that pytest prints for tests can stand next to them, also with the parameters, as in
  `'tests/a.py::TestA::test_x[1-2]'`.
- A line outside of all functions and types is reported with the command that shows what is
  near it, and the exit code is 1.

## Output

Each line of code follows its number and a tab. Doc comments and attributes directly above
a symbol belong to it. Which files and languages work is in `ard skills outline`. Any other
file and one of over 10 MB is an error with exit code 2.

- Several names share one budget. `next:` is the command for the lines that did not fit. Run
  it as it stands.
- Of a part of a data file in a line over the line limit, as in minified JSON, only the part is
  printed, and the first line gives its columns.
- `partial: could not parse line 7` means that symbols can be missing or incomplete around it.
- `see also:` tells which other files declare the symbol or add to it, such as a header in
  C or an extension in Swift.
- With `--json`, columns and rows of a table are in `columns` and `rows`, each with `line`, `end` and `values`,
  next to `total_rows`, `skipped_rows` and `remaining_rows`. Otherwise, `data` has the fields of `ard read` and `symbol` with `kind`, `name`, `start`
  and `end`. Several names or lines give the list `symbols`. With exit code 3, the choices are
  in `candidates`; similar names are in `suggestions` for a file, in `similar` for a directory.

## Arguments and options

{{options}}
