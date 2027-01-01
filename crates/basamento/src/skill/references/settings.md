# Settings that can be swapped

Each row is one key of `basamento.toml`, with its default and what a change makes the next `sync` or `query` do. The full list of keys is in `basamento config`, and each key's details are in the reference `config.md` of the docs.

Costs use four words: **re-read** (the files are parsed again), **re-embed** (passages get new meaning vectors), **download** (a model is fetched, once per user) and **query time** (each search takes longer). A key with no cost in a column costs nothing there.

## Reading files

| Key | Default | Re-read | Re-embed | Download | Query time |
|---|---|---|---|---|---|
| `parse.pdf` | `"pdf-extract"` | yes, the PDFs | the new passages | none | none |
| `parse.readers` | none | yes; runs a command per PDF | the new passages | none | none |
| `parse.ocr` | none | yes; a command per page with no text | the new passages | none | none |
| `parse.timeout_seconds` | `120` | yes, for each command that reads a file | none | none | none |
| `source.respect_gitignore` | `false` | the files it adds or drops | the new passages | none | none |

`parse.pdf` picks the reader: `pdf-extract`, `lopdf`, or a name in `parse.readers`. A custom reader and `ocr` run a command on each file, so ask first.

## Cutting passages

| Key | Default | Re-read | Re-embed | Download | Query time |
|---|---|---|---|---|---|
| `chunk.strategy` | `"markdown"` | no; re-splits | the passages whose text is new | none | none |
| `chunk.max_passage_chars` | `1600` | no; re-splits | the passages whose text is new | none | none |
| `chunk.overlap_chars` | `200` | no; re-splits | the passages whose text is new | none | none |
| `chunk.unit` | `"chars"` | no; re-splits | the passages whose text is new | none | none |
| `chunk.parent` | `false` | no; re-splits | the passages whose text is new | none | results return the larger parent |
| `chunk.context` | `"none"` | no; re-splits | the passages whose text is new | none | none |

`chunk.strategy` takes `markdown`, `recursive`, `fixed` or `semantic`. `semantic` cuts where meaning changes, by `chunk.semantic_threshold`, so its cuts depend on the embedding model.

## Meaning vectors

| Key | Default | Re-read | Re-embed | Download | Query time |
|---|---|---|---|---|---|
| `embed.provider` | `"onnx"` | no | every passage, on a change of model | none for `onnx` | none |
| `embed.model` | `"intfloat/multilingual-e5-small"` | no | every passage | the catalogue model, once: `multilingual-e5-base` is about 1.0 GB | none |
| `embed.provider = "openai"` or `"ollama"` | none | no | every passage | none, but the text is sent away | network time per query |
| `embed.price_per_million_tokens` | none | no | none | none | none |

Remote providers send the passages, and each question, to the service. `sync` names the host and asks first. A remote provider costs money per token: set `price_per_million_tokens` so the estimate is shown.

The medium model downloads more and is slower to index than the small default, but tends to find better matches. When documents and questions are in different languages, also try `meaning` and compare it with `basamento eval --matrix`. The way to decide is to compare the options on the user's own documents and questions with `basamento eval --matrix` (or `eval --guide` on a terminal).

## Storing the index

| Key | Default | Re-read | Re-embed | Download | Query time |
|---|---|---|---|---|---|
| `store.type` | `"sqlite"` | no | the index is built again in the new store | none | depends on the store |
| `store.type = "pgvector"` | none | no | built again | none | `store.index` (`exact` or `hnsw`) chooses the search method |
| `store.type = "qdrant"` | none | no | built again | none | network time per query |

A store change needs a server, a URL in an environment variable, and an answer from the user about where the index should live.

## Searching

| Key | Default | Re-read | Re-embed | Download | Query time |
|---|---|---|---|---|---|
| `retrieve.mode` | `"hybrid"` | no | none | none | none |
| `retrieve.alpha` | `0.5` | no | none | none | none; weight of meaning in hybrid search, from 0 to 1 |
| `retrieve.top_k` | `5` | no | none | none | more passages to print |
| `retrieve.rerank` | `"none"` | no | none | the cross-encoder, about 465.3 MB, once | the second pass reads each candidate |
| `retrieve.rerank_candidates` | `50` | no | none | none | more candidates read, from 5 to 200 |

Changing `retrieve` parses and embeds nothing, so it is the cheapest axis to measure. `retrieve.alpha` only affects hybrid search; words and meaning ignore it. `query --no-rerank` leaves the second pass out for one search. The second pass adds seconds to every question.

## Choosing an order

Change one or two axes at a time. Start with `retrieve` (cheapest), then `chunk`, then `embed`, then `parse`. A change of `parse` or `embed` builds new passages for every file, so measure those last and once.
