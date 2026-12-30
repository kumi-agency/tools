
`arc` runs them on another machine, a node:

```sh
arc push . NODE:DIR && arc run -n NODE -C DIR -- cargo test
arc pull NODE:DIR/report.json ./report.json
```
