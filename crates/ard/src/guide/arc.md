
`arc` runs commands and servers on another machine, a node:

```sh
arc push . NODE:@ && arc run -n NODE -C @ -- cargo test   # @: this workspace's own directory there
arc pull NODE:@/report.json ./report.json
arc start NODE:srv -C @ -- npm start   # a server; arc forward -n NODE 3000 opens its port here
```
