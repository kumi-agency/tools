
`arc` runs commands and servers on another machine, a node:

```sh
arc push . NODE:DIR && arc run -n NODE -C DIR -- cargo test
arc pull NODE:DIR/report.json ./report.json
arc start NODE:srv -C DIR -- npm start   # a server; arc forward -n NODE 3000 opens its port here
```
