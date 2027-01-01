# Setting a collection up

A collection is a folder that basamento indexes. Its settings live in `basamento.toml` at the folder's root, and its index in `.basamento/`.

## Start it

```sh
basamento setup            # in the folder; or: basamento setup PATH --name NAME
basamento sync
```

`setup` writes `basamento.toml` and `.basamento/`, and registers the collection under its name (the folder's name by default). A folder that is already registered keeps its name. `setup` does not read the files.

`sync` reads the `.md`, `.txt` and `.pdf` files under the folder and keeps their passages in the index. A second `sync` with no changes embeds nothing. A file you delete leaves the index on the next `sync`. `.ragignore` at the root excludes files with the same syntax as `.gitignore`.

## Preview a sync

```sh
basamento sync --dry-run          # what would be reused and computed, and the tokens to embed
basamento sync --dry-run --json   # the same as one JSON document
```

`--dry-run` writes nothing and calls no model. It never downloads the embedding model. If the tokenizer is not on disk yet, it reports characters instead of tokens and says that the tokens are known after the first `sync`.

## What needs the user's consent

Ask the user before running any of these. Say what it sends, where, and how big it is.

- **The first `sync` downloads the embedding model.** The default `intfloat/multilingual-e5-small` is about 464.7 MB with its tokenizer, and on Linux the ONNX Runtime library about 7.7 MB. Each download is printed before it starts and shows advancing progress on stderr (an updating line on a terminal, or a line at most every ten per cent without one), and the files are stored once per user in `~/.basamento`. Later syncs need no network.
- **A second pass downloads a cross-encoder.** `rerank = "cross-encoder/mmarco-mMiniLMv2-L12-H384-v1"` in `[retrieve]` needs a model of about 465.3 MB, fetched by `sync` or `query` on first use. The MCP server never downloads it. The second pass adds seconds to every question.
- **The medium embedding model trades size and speed for matches.** `intfloat/multilingual-e5-base` is larger and slower to index than the small default, but tends to find better matches. Compare the choices on the user's own documents and questions with `basamento eval --matrix`.
- **A remote embedding service receives the text.** `[embed] provider = "openai"` sends the passages, and the question of each search, to `base_url`. `ollama` at an address other than this machine does the same. `sync` names the host and the token count and asks `Send ... ? [y/N]`. `basamento sync --yes` confirms without asking: pass it only after the user agrees. `query`, `eval` and `mcp` refuse a remote service that no `sync` has confirmed.
- **Commands the collection runs.** A custom PDF reader in `[parse.readers]`, `[parse.commands]` or an `ocr` command runs on each file it reads. `eval --matrix` asks once, before it starts, to confirm all such commands.
- **A remote source or store.** `s3`, `azblob` and `gdrive` sources, and the `pgvector` and `qdrant` stores, read or write outside the folder. Ask before changing them.

Do not put an API key in `basamento.toml`. Name the environment variable that holds it, with `_env`, such as `api_key_env = "LAB_KEY"`.

## After a change

Run `basamento recipe` (or `basamento recipe PATH`) to change the recipe interactively with the same 6 wizard questions, current values preselected (speed or quality reflects the current second pass setting, and accepting every preselection leaves `basamento.toml` unchanged), and a preview of what the next `sync` must redo. Without a terminal, `basamento recipe` prints the current recipe in words and changes nothing.

Changing `[chunk]` re-splits the files without parsing them again. Changing `[retrieve]` parses and embeds nothing. A change of `embed.model` makes the next `sync` embed every passage again. `settings.md` lists the cost of each key.
