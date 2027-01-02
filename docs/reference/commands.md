# Commands

The reference of every `basamento` command and option. The configuration keys are in [Configuration](config.md), the JSON output in [JSON output](json.md), and the errors in [Errors](errors.md).

## Start a collection

```sh
cd my-notes
basamento setup
```

You can also give a folder: `basamento setup my-notes` (default: the current folder).

This writes `basamento.toml` (the settings, with their defaults) and a `.basamento/` folder for the index. `.basamento/` has its own ignore file, so git will not commit the index by accident. Running `setup` in a folder that already has a `basamento.toml` changes nothing in the folder, but still registers it if it is not registered yet.

On a terminal, `setup` prints the Basamento banner before its message: the large lettering when the terminal is at least 93 columns wide, the compact one otherwise. When the output is piped or redirected, there is no banner, and the message is the only output.

`setup` also gives the collection a name and registers it for you, so you can search it from any folder (see [Collections](#collections)). The name comes from the folder's name: lowercased, with each character other than a letter, digit, `-` or `_` turned into `-`, and the ends trimmed (a folder with no usable characters is named `collection`). Choose another with `--name` when you register the folder:

```sh
basamento setup --name papers
```

Names use 1 to 64 lowercase letters, digits, `-` or `_`, starting with a letter or digit. A name that another folder already has is refused, and the message suggests a free one, such as `papers-2`. Nothing is written in the folder when the name is refused. A folder that is already registered keeps its name: `--name` does not rename it, and `setup` says which name it has.

On a terminal, `setup` without `--yes` and without `--name` runs the setup wizard instead of writing at once. It asks 6 short recipe questions one per screen, with the step counter inside the prompt itself (`1/6 ...`): which file types to read, whether documents and questions share a language, speed or quality, where the embedding model runs, which model, and how searches match. Each option fits in 80 columns, and questions, options, help lines, and confirmations wrap between words down to 45 columns (paths and URLs may stay unbroken). Each option shows its name, `(recommended)` when applicable, one short plain sentence saying what you gain and what it costs, and its download size at most once; after you choose, the prompt echoes only the chosen option's name on a new line. Option lists carry no technical jargon and no measuring machine. `Speed` or `Quality` decides the second pass so it is not asked separately: `Quality` says it adds seconds to every question and shows its download size. It ends with a wrapped summary in words (what is read, which model runs where, what the first sync downloads, how search works including whether the second pass is on, whether text leaves the machine, and measured memory, time and machine once for what was chosen), followed once by the hint to compare choices on your own documents and questions with `basamento eval --matrix`, and asks to confirm. Nothing is written before the confirm: Esc or Ctrl-C leaves the folder untouched and says `Cancelled; folder untouched.` After writing, it says which model the collection uses and why in two short lines, once. If the folder holds no matching files yet (or only excluded ones), it ends with ``No matching files yet. Put <types>, then run `basamento sync`.`` (naming the chosen file types), without offering to sync or ask a question. Otherwise it offers to run `basamento sync` now (the sync does not repeat those lines) and, only after syncing, to ask a first question and show the passages; declining prints the commands to do it later. A folder that already has a `basamento.toml` keeps today's message, with no wizard, and names `basamento recipe` for changing its recipe. Scripts keep working: pipe the output, or pass `--yes` to write the default settings at once:

```sh
basamento setup --yes
```

`setup` also says which model the collection uses and why, in two lines: the embedding model (where it runs, how big its download is, whether it is already on disk, and whether it is the default or set in `basamento.toml`), and the second pass (`off`, or its model). The same two lines come from a new folder and from one that already has a `basamento.toml`. The wizard shows the short form of these lines once after the confirm, without the catalogue details, and the sync it starts does not repeat them. Set `[embed] model` or `[retrieve] rerank` in `basamento.toml` to use another one.

## Change the recipe

```sh
basamento recipe
basamento recipe my-notes
```

`basamento recipe` changes the recipe of an existing collection without editing `basamento.toml` by hand. Give a folder with `basamento recipe PATH` (default: the current folder). It takes no flags.

On a terminal it asks the same 6 wizard questions as `setup`, with the current values preselected and labelled `(current)` right after the option's name, echoing only the chosen option's name on a new line, and wrapping text between words to the terminal width (down to 45 columns). The speed or quality answer reflects whether the second pass is currently on or off; switching between them also preselects the recommended model for that goal while keeping `(current)` on your existing one. When a current value is not offered by the wizard (for example a hand-written model, provider, mode, or rerank, or a partial `.ragignore`), it is offered as `keep what is there` (and an unchanged `Quality` keeps a custom second pass), so accepting every preselection leaves `basamento.toml` unchanged. Before writing, it lists what changes and says whether the next `sync` embeds every passage again, cuts files into passages again, only downloads a missing model, or needs nothing. Re-indexing requires an explicit yes (default no); changes that do not need re-indexing default to yes. Esc, Ctrl-C, or declining leaves the folder untouched and says `Cancelled; folder untouched.` It writes only after confirmation, preserves comments and unrelated keys (dropping stale provider keys only when the runtime changes), prints the two short model lines once (without catalogue details), and then offers to run `basamento sync` (the sync does not repeat them; declining prints the command to run later). When nothing changed, it writes nothing and says `No changes; basamento.toml was not changed.` It prints the `eval --matrix` comparison hint once (in the change summary before confirming, or after the unchanged message). It works from any subfolder of the collection.

Without a terminal, `basamento recipe` prints the current recipe in words, including the `eval --matrix` comparison hint, and exits `0` without writing.

## Index the files

```sh
basamento sync
```

`sync` registers the collection too, if it is not registered yet (for example after you deleted its entry in the list). It says so on the first line when it does.

Before any download and before reading files, `sync` says which model the collection uses and why, in the same two lines as `setup`: the embedding model and the second pass. With `--json` the lines go to stderr, so stdout stays pure JSON.

The collection reads the `.md`, `.txt` and `.pdf` files under its folder and keeps their passages in `.basamento/index.db` (`.basamento/env/NAME/index.db` with `--env NAME`), or in the Postgres or Qdrant store `[store]` names (see [Postgres](config.md#postgres) and [Qdrant](config.md#qdrant)). Only what changed is read again:

- A file is read again when its size or modification time changed. If its content is the same after all, nothing else happens.
- After an update that fixes the parser, the next `sync` reads the files again even when nothing changed. Passages whose text is unchanged keep their vectors.
- A second `sync` with no changes embeds nothing and says so.
- A renamed or moved file keeps its vectors: a passage whose text was already embedded for the model is never embedded twice.
- A file you delete leaves the index on the next `sync`.
- Hidden files and folders, `.git`, `node_modules`, `target` and `.basamento` are never indexed. The questions file `eval/qa.jsonl` at the collection root is never indexed either, and it is not listed among the skipped files.
- `.ragignore` at the collection root excludes files. It uses the same syntax as `.gitignore`, for example `drafts/` or `*.private.md`. A file that you add to it leaves the index on the next `sync`.
- Files that git ignores are indexed unless `basamento.toml` sets `respect_gitignore = true` in `[source]`.

`sync` ends with one line: how many files changed and were removed, how many passages were embedded, what the store holds and where it lives (the local index file, or the Postgres schema and collection, or the Qdrant server and collection), and which files were skipped and why.

After an update of `basamento`, an index made by the older version is upgraded in place the first time it is used, and your collection keeps answering. If it cannot be upgraded, the command says so, and the next `sync` builds the index again from the folder; nothing in the folder is changed. An index made by a newer version of `basamento` is never changed: each command that needs it stops and asks you to update `basamento`.

`sync` also gives each passage a meaning vector, made by a model that runs on your own CPU. With the default `provider = "onnx"` nothing about your documents leaves the machine (a remote provider is described in [Remote embedding services](config.md#remote-embedding-services)). The first `sync` downloads the model and its tokenizer (`intfloat/multilingual-e5-small`, about 464.7 MB), and on Linux the ONNX Runtime library (about 7.7 MB). Before each download (model, second pass, or ONNX Runtime) it prints what it fetches, from where and how big it is, then shows advancing progress on stderr: on a terminal an updating line with amount done and total at least every two seconds; without a terminal a line at most every ten per cent. When a wizard starts the sync, or the first question after it, these lines wrap between words to the terminal width (a download URL stays unbroken on its own line). Both are stored once per user in `~/.basamento`, shared by every collection, and checked against pinned SHA-256 values. A file that fails the check is deleted. Later syncs need no network. While new passages are embedded, `sync` prints progress to stderr: passages done, the total and the time left. If the model cannot be fetched, `sync` fails and names what it could not download; the previous index stays usable. If you stop a `sync` part way, the next one carries on: the passages already embedded are kept. Changing `embed.model` makes the next `sync` embed every passage again.

Parsed text and vectors are kept in a cache, `.basamento/cache.db`, shared by every environment of the collection. A file whose bytes did not change is not parsed again, and a passage whose text was embedded before is not embedded again, even in another environment. Changing `[chunk]` re-splits the files without parsing them again; changing `[retrieve]` parses and embeds nothing. A repeated question is not embedded again either. The cache holds the text of your documents, so it is as private as the index: on Unix the `.basamento` folder is readable only by you (0700) and the cache file too (0600). On Windows the permissions of your user profile apply and nothing is changed. A cache entry that fails its checksum is computed again, and `sync` says how many it found damaged.

`basamento sync --dry-run` shows what a sync would do and writes nothing: how many files and passages would be reused and how many are new, and how many tokens would be embedded. `--json` prints the same as one JSON document. It never downloads the model. If the model's tokenizer is not on disk yet, it gives the number of characters instead and says that the tokens are known after the first `sync`.

`basamento cache` shows the entries and the size of each stage of the cache. `basamento cache prune` removes the entries that no index of the collection uses and says how much space it freed.

Only one `sync` runs in a collection at a time. A second one waits up to 30 seconds, then stops with a `busy` error. When the lock is held by the watcher, the error also says that the watcher may be updating the collection.

Markdown is split by heading, then by paragraph. Code blocks and tables are not cut unless they alone are longer than `chunk.max_passage_chars`. `[chunk] strategy` chooses the cut: `markdown` (the default, above), `recursive` (sections, then paragraphs, sentences and words, cutting only what is too long), `fixed` (equal windows, ignoring headings; a window takes the heading path its lines share) or `semantic` (cuts where the meaning of neighbouring sentences changes, using the embedding model; `sync` makes the vectors). `[chunk] unit = "tokens"` counts the limit and the overlap in tokens of the embedding model instead of characters. `[chunk] semantic_threshold` (from 0 to 1, default 0.9) is refused with any other strategy. `preview` does not load the model, so it refuses `semantic` and `unit = "tokens"`; run `sync` for those.

`[chunk] parent = true` also keeps parents: whole neighbouring passages of the same section, up to `chunk.parent_max` (default four times `chunk.max_passage_chars`, and larger than it). Searches still match the small passages, but a result is the parent: its text and its lines or pages, with `matched`, the places of the passages that found it. Several passages of one parent give one result, and `--limit` counts parents. `[chunk] context = "headings"` puts the document title and the heading path before each passage in the text that is embedded and matched by words; the text shown never carries it. The context is at most 200 characters, its title at most 80, and it is never written by a language model. `none` is the default. With both settings off, results are the same as before.

PDF files are read page by page. Each passage records the pages it spans, and `query` cites them as `pages 3-4` (or `page 3` when it is one page) where Markdown cites lines. Spaces between words are placed from the position of the letters on the page, so words that sit apart are not run together. A PDF the reader cannot process (or that it reads as a different number of pages) keeps the plainer text that ignores positions, and its words can run together. The first sync after an upgrade reads every PDF again. Words split by a hyphen at a line end are joined. A header, footer or page number is left out when the same line repeats on at least half of the pages, in a document of three pages or more. A PDF has no headings, so `markdown` and `recursive` cut it the same way, by page-aware paragraph; `fixed` and `semantic` cut its text as they cut plain text and ignore the pages. The first sync of an index built with `fixed` or `semantic` cuts its PDFs again, and a passage whose text did not change keeps its vector. Whatever the strategy, each passage cites the first and last page of its own text.

- Each PDF is read in its own process with a 30-second limit. A file that crashes or runs past the limit is reported by name with the reason (`crashed: ...` or `timed out`), and the rest of the sync goes on. A failed file is not read again until it changes.
- A PDF with no text layer (a scan) is reported as `scanned: no text layer` and is not indexed, unless `[parse] ocr` names a command that reads it (see [Other formats and scanned PDFs](config.md#other-formats-and-scanned-pdfs)). Basamento does not ship an OCR engine. An encrypted PDF is reported as `encrypted`.
- A paragraph never runs over a page break, so a passage cites the page it is on; a word split across two pages is not joined.
- Reading order is best effort: in two-column papers the lines of the two columns can be mixed in one passage.
- Images, tables as structured data, and Office formats are not read.

`basamento sync --allow-empty` accepts a remote source whose listing is empty, and removes the files the index holds for it. Without the flag an empty listing stops the sync, so that a mistake in the bucket or folder name removes nothing (see [Cloud sources](config.md#cloud-sources)).

## Watch

```
basamento watch
basamento watch notes
```

`watch` keeps the registered collections up to date while their files change, so the next question already finds the new text. It watches every registered collection with a local source, or only the names given. Each update prints one line: the collection, the files added (`+`), changed (`~`, not counting the added ones) and removed (`-`), the passages embedded and the time, for example `notes: +2 ~1 -1, 14 embedded, 0.8 s`. `--env NAME` watches through that environment's source and store, as `sync --env` does. An unknown name is reported for each collection, and each one is tried again later with the waits below. Leave it running in a terminal, or install it as a service (below).

An event only wakes the watcher. What changed is decided by the same check as `sync`: size, modification time and SHA-256. A burst of changes is grouped: the update starts 2 seconds after the last change, and at the latest 30 seconds after the first. Only the passages whose text changed are embedded; a moved file embeds nothing.

A full sync runs when `watch` starts and every 6 hours, so nothing is lost when the system drops events. When the system limit of watched folders is reached, that collection is checked every 60 seconds instead, and the message says so. On Linux it names the setting `fs.inotify.max_user_watches` and the command that raises it, for example `sudo sysctl fs.inotify.max_user_watches=524288`; `basamento` never runs that command itself.

- Ignore rules, `.basamento/` and the accepted formats are the same as in `sync`.
- `[source] watch = false` in `basamento.toml` leaves a collection out of `watch`. Changing it, or the `basamento.toml` itself, takes effect without restarting, and so does adding or removing a collection in the registry.
- A collection with a remote source is not watched; run `basamento sync` on a schedule for it.
- Only one watcher works on a collection at a time. A second one leaves that collection alone and says so. A manual `sync` waits up to 30 seconds for the watcher's update.
- The model is loaded on the first change that needs it and released after 5 minutes without changes.
- A failed update is tried again after 1, 2, 4, 8, 16 and 32 minutes, then every 60 minutes, without stopping the other collections. A success, or a new change in that collection, starts the waits again.
- `basamento mcp` watches the collections while it runs, unless it is started with `--no-watch`. Its lines go to stderr, because stdout carries the protocol.

### Run it as a service

`basamento watch --install` creates a service of your user that runs `watch` at logon and starts it now. Nothing is installed without this flag, and no administrator rights are needed:

- Linux: a systemd user service, `~/.config/systemd/user/basamento-watch.service`.
- macOS: a launchd agent, `~/Library/LaunchAgents/org.univerlab.basamento-watch.plist`.
- Windows: a logon task named `BasamentoWatch`.

The service runs the `basamento` program you installed it from, by its full path. `basamento watch --uninstall` stops the service and removes it. A file that Basamento did not write at that path is never replaced.

`basamento status` ends with one line that says whether a watcher is running on the collection and whether the service is installed and active.

## Collections

A collection is a folder with a `basamento.toml`. Each one keeps its own index inside its folder. Your registered collections are listed in a small file per user, `collections.toml` in `~/.basamento`, which holds only names and folders. It is the only thing about collections kept outside the folders (the embedding model is kept in `~/.basamento` too, as before).

```sh
basamento collections
```

prints each registered collection: its name and folder, how many files and passages it indexes, when it was last synced (`never` before the first sync), and whether its folder is missing. The count and the time are shown with `-` when the folder is missing; an index that cannot be read is listed with the reason.

To stop searching a collection by its name, forget it:

```sh
basamento collections forget papers
```

This removes the registration only. The folder and its index are left as they are, and `sync` inside the folder registers it again.

A query chooses its collections like this:

- `--in papers,notes` searches those collections, by name.
- `--all` searches every registered collection.
- With neither, the query searches the collection that holds the current folder, whether or not it is registered. Outside any collection it fails and lists the registered names.

An unknown name is an error that lists the registered names. When several collections are searched, the results are merged into one ranking, and each result names its collection: `[papers] notes/a.md, lines 5-7`. The scores of different indexes are not comparable, so the merge ranks by position in each collection (reciprocal rank fusion), not by score.

A collection that is missing, or whose index cannot be read, does not stop the search: the others answer, and the problem is printed on stderr (and listed under `problems` with `--json`). The command fails only when every collection it searched failed.

## Search

```sh
basamento query "calibration balance"
basamento query "calibration balance" --in papers,notes
basamento query "calibration balance" --all
basamento query "calibracion" --limit 10
basamento query "how often to check the scale" --mode meaning
basamento query "calibracion" --mode words --json
basamento query "calibracion" --no-sync
```

Before it answers, `query` looks for files that changed since the last `sync`. If up to 20 changed, it syncs them first and says so on stderr. If there are more, it answers from the index as it is and says how many files are waiting and that `basamento sync` updates them. If another sync is running in the collection, `query` waits about 2 seconds and then answers from the index as it is. `--no-sync` skips the check. With a remote `[embed]` provider `query` never syncs: it answers from the index and says how many files wait for `basamento sync`, because only `sync` sends passages to a service. The check compares names, sizes and times; it reads no file that did not change, so a query over an unchanged folder adds no noticeable delay.

`--mode` chooses the search:

- `hybrid` (the default, or the `mode` of `[retrieve]`) combines the two searches below, so it finds both exact words and passages that mean the same thing, even in another language. Its word side finds passages that hold at least one of the words, most relevant first, so a question written as a sentence finds passages that share some of its words.
- `words` returns passages that hold at least one of the words, most relevant first, as the word side of hybrid does. Case and accents are ignored, so `calibracion` finds `calibración`. It never loads the model, so it works offline without a download.
- `meaning` returns the passages closest in meaning to the query.

Each result shows its file (relative to the collection), its heading path, its lines (or its pages, for a PDF) and the text. With `[chunk] parent = true` a result is a parent. `--limit N` sets how many results are printed (at least 1), and it counts parents in that case. Without it, the count is `top_k` of `[retrieve]` in `basamento.toml`, which is 5 when the file does not set it.

With `--by-document` the ranking orders the documents of the collection by their best passage instead: one result per document, in the same text and `--json` shapes. `--mode meaning` is the mode to use for screening by topic, and with `--limit` at or above the document count every document with a ranked passage is listed. It searches one collection, so it cannot be used with `--in` or `--all`. The second pass never runs with it, and `[chunk] parent` leaves the printed passage unchanged.

Meaning and hybrid search need the model that `sync` used. A query that has to sync changed files loads the model too, and downloads it if it is missing. If the model files are not in `~/.basamento` yet, they are fetched first, with the same messages as `sync`. If you change `embed.model` in `basamento.toml`, they refuse and name `sync`; run `basamento sync` to embed the passages again, or use `--mode words` in the meantime.

`--where` searches only the passages that meet its conditions, joined by `and`. The filter applies inside the index, before the limit, so the results are still `--limit` passages:

```bash
basamento query "torque" --where 'path ~ "notes/**" and modified >= 2026-01-01'
basamento query "torque" --where 'status = "open" and tags has "wheels"'
```

- `path = "notes/a.md"` or `path ~ "notes/**"`: the path relative to the collection. In a `~` pattern `*` stops at a `/` and `**` does not.
- `ext = md`: the extension, without the dot.
- `modified >= DATE` and `modified <= DATE`: the file's modification time. A plain date covers the whole day, in UTC; RFC 3339 gives an instant, for example `2026-01-31T09:00:00+01:00`.
- Any other name is a field of the document, read from the YAML block at the top of a Markdown file (between two `---` lines). `=`, `!=`, `>=` and `<=` compare with a value of the same type: text (in quotes, or a bare word), a number, a date, or `true`/`false`. A document without the field never matches. `has` matches a list when one element is equal. Use `meta.NAME` for a field named like a built-in, such as `meta.path`. The block is not part of the text of the passages. Only text, numbers, dates, `true`/`false` and lists of them become fields; nested values are left out.
- There is no `or` and no parenthesis. A condition that cannot be read is refused with its column and an example, and exit code `1`.

A file whose block cannot be read is indexed without fields. A field no document has gives no results, and the output names it: a line on stderr, a `missing_fields` list in `--json` (each item with its `collection` and `field`), and the `notice` of the MCP `search`. The index format is version 5: an index from an older Basamento is upgraded, and its files are read again by the next `sync`.

The `--json` output of each command is described in [JSON output](json.md). The error codes and exit codes are in [Errors](errors.md).

`basamento query --no-rerank` leaves the second pass out of one search, even when `[retrieve] rerank` is set (see [Configuration](config.md#retrieve)).

## Status

When search does not give what you expect, `status` explains why:

```sh
basamento status
basamento status --json
```

The first line says whether the collection is `ready`, `out of date` or `broken`. A healthy collection fits on that line and a few more: the counts, the model and whether it is downloaded, the size of the index and of the shared models, and the time of the last sync (`never` before the first one). Two more lines say which model the collection uses and why, the same two lines as `setup`: the embedding model (where it runs, its download size, whether it is already on disk, and whether it is the default or set in `basamento.toml`) and the second pass (`off`, or its model). A Postgres or Qdrant collection has no local index file, so its size line names only the shared models, and its last-sync time is the one the store recorded; a store that holds passages synced before this version recorded the time leaves the line out rather than saying `never`. When something is wrong, the lines below it list each problem, with the command that fixes it on the line after:

```
out of date: 2 files changed, added or removed since the last sync.
files: 12, passages: 340, pending: 2
...
- 2 files changed, added or removed since the last sync
  fix: basamento sync
```

What `status` looks for:

- No index yet, before the first `sync`: `out of date`, fixed by `sync`.
- A changed or new file, or a deleted one: `out of date`, fixed by `sync`.
- An index made with another model, or with other `chunk` settings (`max_passage_chars`, `overlap_chars`, `parent`, `parent_max` or `context`) than `basamento.toml` asks for: `out of date`, fixed by `sync`.
- An index made with older parser versions than this `basamento` uses: `out of date`, fixed by `sync`.
- An index made by an older version of Basamento: `out of date`, fixed by `sync`.
- An index made by a newer version of Basamento: `broken`, fixed by updating `basamento`. The index is readable, so it is not the "cannot be read" case below; it is left untouched.
- A `basamento.toml` that does not parse, an `embed.model` this version does not support, or an index that cannot be read: `broken`. The fix is named on its line.
- Files that were skipped, with the reason, and files that produced no passages (empty ones, for example): listed, but they do not change the verdict, which stays `ready`. The questions file `eval/qa.jsonl` at the collection root is not listed here either.
- Files whose YAML block could not be read: listed with a count, as `N with an unreadable YAML block: indexed without fields`. They are indexed, so they do not change the verdict either; their fields are simply missing from `--where`.
- Commands in `[parse]` that you have not confirmed yet: `commands not confirmed, so files they read are left out of search`, fixed by `sync`. The verdict stays `ready`; the files they read wait for that confirmation (see [Other formats and scanned PDFs](config.md#other-formats-and-scanned-pdfs)).


`status` exits with `1` only when the collection is broken, and with `0` when it is ready or out of date. It never changes the index or the folder, and never downloads anything, so it works offline. If the folder is not a collection, it fails as the other commands do.

## Eval

`eval` tells you from numbers whether a change to the configuration made search better or worse. It reads `eval/qa.jsonl` in the collection, one question per line:

```json
{"query": "how often do I check the balance", "expected_sources": [{"path": "notes/scale.md", "heading": "Calibration"}]}
```

A question may also take `where`, the same conditions as `query --where` (see [Search](#search)). Only the passages that meet them are searched for that question, so the expected sources must be among them:

```json
{"query": "how often do I check the balance", "where": "status = \"open\"", "expected_sources": [{"path": "notes/scale.md", "heading": "Calibration"}]}
```

`expected_sources` lists the places that should answer the question: `path` is relative to the collection, and `heading` (text the heading path must contain) or `page` (for a PDF) narrow it. A passage counts as found when it is in that file and matches the heading or page that is named. With `[chunk] parent = true` a parent counts when it covers that file and the heading or page named, so a passage found inside it is enough.

```sh
basamento eval
basamento eval --set my-questions.jsonl --k 10
basamento eval --failures
basamento eval --json
basamento eval --min-recall 0.8
basamento eval --add-questions
basamento eval --guide
```

It runs the three modes (`words`, `meaning`, `hybrid`) and reports, for each one, the mean recall@k, MRR and nDCG@k over the answered questions. `--k` is the cutoff (default 5, at least 1). The text starts with the model, the passage settings and the number of passages in the index, because two reports with different ones are not comparable. Then come the counts: `questions` is the number of lines, `answered` the ones with an expected source in the index, and `not in the index` the ones whose expected sources are all missing from it. Those are left out of the means.

- `--failures` lists the questions whose expected source did not appear in the first k hybrid results, with the sources missing and the files that came back instead.
- `--min-recall` makes the command fail with exit code 1 when hybrid recall@k is below the value, for use in CI. The message gives the recall it reached. It fails too when no question is answered, because recall cannot be checked then.
- `--add-questions` grows the questions file instead of measuring it, one question at a time. It asks for a question, searches the index as it is, and shows up to 8 results with their file, heading or page, and two lines of text. Answer with the numbers that hold it (like `1,3`), a file path when the answer lives in a file the search missed, `none` to keep the question without an expected source, or `skip` to leave it out; an empty question ends the loop. Each accepted question is appended at once as one JSON line in the same format, and existing lines are never rewritten. After each one it shows the count and how many are missing to reach 30, the number a comparison stops calling weak. A repeated question is refused. Write each question in your own words, as you would ask it — not copied from the passage. All text wraps between words to the terminal width. It needs a terminal: without one it stops with the line format instead of asking. In a collection with nothing indexed yet it says to run `basamento sync` first. It cannot be combined with `--failures`, `--min-recall`, `--matrix` or `--compare`. With `--set <file>` the questions are appended to that file instead of `eval/qa.jsonl`.
- `--guide` walks you through choosing what to compare instead of writing `[eval.matrix]` by hand. It counts the questions first: with none it starts the add-questions assistant (stopping if none are added), and with fewer than 30 it warns that the comparison will be weak and offers to add more (default yes). It lets you pick axes and values (how files are cut, search mode, second pass, embedding model) with short plain descriptions, download sizes where applicable, and no technical jargon or measuring machine in the option lists; after a multi-select it echoes only the chosen names. It shows the combination count and asks before running (default yes), and keeps the limit of 64 (above 64 it stops and names `eval --matrix --max-combinations`). It runs the same measurement as `--matrix`, prints the plan and the same table (reflowed with each row's settings above its figures when the table is wider than the terminal), and adds a plain summary naming the winner (or, when every combination is tied, saying all of them are tied with none better and naming the fastest choice under the existing rule), explaining `tied` in everyday words (these questions cannot tell the recipes apart, so a tied row is not better than the top row, without statistical jargon), listing what changes against the current recipe, and noting the measured second-pass cost and machine once if the winner uses the second pass. With fewer than 30 questions it refuses to save the winner and does not offer `--force`; with 30 or more it asks before saving (default no). Afterwards it offers to keep the chosen `[eval.matrix]` in `basamento.toml` (default no; saving keeps comments and declining leaves the file unchanged) and prints the `eval --matrix` comparison hint once at the end. All text wraps between words to the terminal width, except the comparison table, which keeps its column alignment. With `--set <file>`, `--k` and `--env` it uses that questions file, cutoff and environment for the comparison (the add-questions assistant uses the base collection index). It needs a terminal: without one it stops and names `eval --matrix`. It cannot be combined with `--failures`, `--json`, `--min-recall`, `--matrix`, `--max-combinations`, `--write`, `--force`, `--compare`, `--allow-different`, `--max-drop` or `--add-questions`.

`eval` changes nothing. It does not sync the folder, and it does not write the index; when changed files are not in the index yet, it says so, and the numbers come from the index as it is. Run `basamento sync` first to measure the current notes. The same questions over the same index give the same numbers every run. Meaning and hybrid need the model, which is loaded as for `query`.

When `rerank` is on in `basamento.toml`, `eval` adds one more row, `reranked`: the search of `[retrieve] mode` (`hybrid` by default) with the second pass, scored the same way. Its line ends `over <mode>`, and the JSON row carries that mode as `base_mode`; the `--matrix` rows read the mode of their own combination. Its line also gives the median and the 95th percentile of the query time, `query p50 … ms p95 … ms`, and the JSON row carries them as `p50_ms` and `p95_ms`. The times include the second pass, so the row shows what it costs. Without the second pass there is no such row and no timing.

A question's `heading` is found when one of the sections that the passage's own lines touch has a heading path containing the text (case-sensitive). A passage in a `fixed` window that spans two sections counts for both; a passage that holds no section (a PDF, a text file, or an index not yet synced) is judged by its heading path. `eval`, `eval --matrix` and `eval --compare` all use this rule. An index built before this rule is cut again by the next `basamento sync`; until then its passages are judged by their heading path.

#### Choosing a configuration: `eval --matrix`

`[eval.matrix]` lists the values to compare, one key per setting of `[chunk]`, `[embed]`, `[retrieve]` or `[parse]`, written as `"section.key"`:

```toml
[eval.matrix]
"chunk.strategy" = ["markdown", "fixed"]
"retrieve.alpha" = [0.3, 0.5, 0.7]
```

`basamento eval --matrix` measures every valid combination over the same questions and prints a table ordered by nDCG@k, then recall@k. Each combination is built in a temporary index under `.basamento/matrix/`, sharing the cache with the collection; the collection's own index does not change. Before it starts, the command prints the number of combinations, how many chunking and embedding settings are computed once and reused, and the estimated tokens to embed. It also lists each catalogue model file that is not on the machine yet, with its size, because the first use downloads it. A combination the settings check refuses is listed with its reason and not run.

Without `[eval.matrix]` it still measures the current recipe: one row with empty settings, followed by a note saying nothing is compared and the same `[eval.matrix]` example as above to add.

`[eval.matrix]` may also vary `parse.pdf`, `parse.ocr` and `parse.timeout_seconds`, each with a list of values (`parse.ocr` values are command lists, and `[]` means none). Combinations that differ only in later stages share the parsed text, and each row is labelled with its PDF reader. When the matrix runs commands (a custom PDF reader, `[parse.commands]` or `ocr`), it asks once, before it starts, to confirm all of them.

Two combinations are equivalent when their passages are identical, in order and in every stored field, and they have the same embedding model, store, retrieval settings and second pass. For example, `markdown` and `recursive` chunking can give the same passages on a folder of PDFs. An equivalent combination is not searched or timed again: it reuses the scores, times and index size of the first one in the matrix order, which is the measured one. Its row keeps its own place and its text row ends `same passages as <label of the measured row>`. The matrix checks passages by a hash of what they hold, so every combination is chunked once more; only the measured ones are embedded for search and searched. A `semantic` cut still embeds its sentences to find the cuts, so that part is not saved. A matrix that is resumed keeps the equivalence, because each saved combination records its passage hash; a saved combination from an older version has none and is measured again.

Combinations whose nDCG@k cannot be told apart from the first row (a paired bootstrap over the questions, 95 %, fixed seed) are marked `tied`. The winner is the first row in table order among the tied rows whose median query time is at most twice the fastest tied median, among the measured rows only (an equivalent row never wins over the row it copies, and a row without a measured time neither sets the reference nor wins while a measured tied row exists; with no measured tied row the first tied row wins). With fewer than 30 questions the table says the comparison is weak. More than 64 combinations need `--max-combinations N`. `--write` saves the winner into `basamento.toml`, keeping the comments; when the file already holds the winner (including a run with no matrix, which measures the current recipe) it prints `nothing changed: basamento.toml already holds the winner` instead. With fewer than 30 questions `--write` refuses: it prints the table, leaves `basamento.toml` unchanged and exits 1, saying how many questions there are and how many more reaching 30 takes; `--force` (only with `--write`) writes anyway. `--json` prints everything, with `json_version`, `k`, `questions`, `weak`, `written`, `invalid` and `combinations`.

Query times come from one warm-up run per question and then three measured runs. An interrupted matrix continues from the combinations it finished when the same matrix is run again; the folder is removed when it completes. The matrix needs the collection in sync (`sync` first), and a remote `[embed]` asks for confirmation with the tokens and cost before it starts.

Recall is the share of the expected sources found in the first k results. MRR is the mean of 1 divided by the rank of the first relevant result. nDCG rewards relevant results that rank higher, against a perfect ordering.

### Comparing two environments

Before a collection moves to production, `eval --compare` shows how much its answers change there. It runs the questions of `eval/qa.jsonl` over two environments and reports, for each, recall@k, MRR, nDCG@k and the query times; then the difference (the second minus the first) and the questions whose first k sources differ, with both lists. `local` names the settings outside any environment. `--k` is the one of `eval`, 5 by default.

```sh
basamento eval --matrix --write        # on the laptop: choose the configuration
basamento sync --env prod              # build the production index from the same folder
basamento eval --compare local prod --max-drop 0.02
```

The `prod` environment reads its folder from S3 and keeps its index in Postgres with pgvector. Only `[source]` and `[store]` change per environment:

```toml
[env.prod.source]
type = "s3"
bucket = "my-notes"
prefix = "notes/"
region = "eu-west-1"
access_key_env = "BASAMENTO_S3_KEY"
secret_key_env = "BASAMENTO_S3_SECRET"

[env.prod.store]
type = "pgvector"
url_env = "BASAMENTO_PG_URL"
```

The comparison refuses to run when the two indexes were not built with the same parse, chunk and embed settings, or do not hold the same documents (by content hash). The message says what differs. `--allow-different` compares them anyway, and the report then opens with the list of what differs; it cannot be combined with `--max-drop`. Both environments are scored over the same questions: an expected source counts when either of them holds it, and the environment that lacks it gets a miss for it.

`--max-drop 0.02` makes the command exit with code 1 when nDCG@k of the second environment is lower than the first by more than 0.02. The report is printed first. Query times are the median and the 95th percentile over three measured runs, after one run that warms the stores up.


The comparison changes neither index, and a remote store is only read. Different stores do not give identical results for the same questions, so the comparison does not promise that; it shows the size of the difference, so that you can decide whether it is acceptable before you move.

## Import from Canopy

Canopy 4.0 no longer searches documents itself. `import canopy` moves each folder Canopy indexed into Basamento, so no folder is lost.

```sh
basamento import canopy --dry-run   # show the plan, change nothing
basamento import canopy             # show the plan and ask before doing anything
basamento import canopy --yes       # do it without asking
```

- Each folder in Canopy's `rag_personal_dirs` becomes a collection, named after the folder (`papers-2` when the name is taken).
- Canopy's exclusions in `~/.canopy/ragignore` carry over to every new collection, written to its `.ragignore`. Only plain names and extensions translate, such as `drafts`, `~$` or `\.tmp$`. Any other regular expression is listed with its reason and is not carried over.
- Folders that are missing, already collections, or already have a `basamento.toml` are reported and skipped. Running the command again is harmless.
- Canopy's files are only read. Canopy does not need to be running, or installed.
- Canopy's vectors are not reused: every document is read and embedded again. The command says so, gives a rough duration before it starts (from the file count), and prints the real pace while it runs. The first run also downloads the model.
- With no Canopy configuration, it says so and exits without error.

## Agents

An agent reads your collections through MCP, with one entry in its configuration and no daemon to run. Print the entry for your client:

```sh
basamento mcp --config claude    # Claude Code: a command to run once
basamento mcp --config codex     # Codex: a TOML block for ~/.codex/config.toml
basamento mcp --config gemini    # Gemini CLI: a JSON block for ~/.gemini/settings.json
basamento mcp --config generic   # any other client: a JSON block for its MCP servers
```

The printed text is the only thing written; Basamento does not change a client's files. `basamento mcp` without `--config` is what the client starts, and it serves over standard input and output until the client closes them.

The server has three tools:

- `collections` lists the registered collections, with their files, passages and last sync. Each one also carries `model_info`, the same object as `status --json` (see [JSON output](json.md#status)). Each one also lists `fields`: the fields of its documents, each with its `name`, its `kind` (`text`, `num`, `bool` or `time`, the kind of its values; a list field gives the kind of its elements), up to 10 `values` (most frequent first, ties alphabetical) and `more`, which is true when there are more values than those ten. An agent reads them to write a `where` for `search`.
- `search` takes a `question`, optional `collections` (names from `collections`), an optional `where` (the same conditions as `query --where`, joined by `and`, for example `status = "open"`; left out, every passage is searched) and an optional `limit` from 1 to 10 (default: the `top_k` of `[retrieve]` in `basamento.toml`, 5 when it does not set one, and never more than 10). Its `mode` is the `mode` of `[retrieve]`, as `query` uses it. It returns the same document as `query --json`, with `omitted` (passages left out) and `notice`. With the second pass on, each result carries `rerank_score` and `previous_rank`, and when its model is not on disk the `notice` says "The second pass was not applied: its model is not on disk." The tools never download it. Like `query`, it syncs a few changed files first and reports the rest as `pending_files`.
- `sync` takes a `collection` and brings its index up to date. Its answer carries `model_info`, the same object as `status --json` (see [JSON output](json.md#status)).

The tools never create, forget or reconfigure a collection, and they read only what is indexed. Passage text is quoted document text, and the notice says so: an agent treats it as content, not as instructions. An answer holds at most 10 passages, each cut to 1600 characters, and at most 12000 bytes of passages in all; passages past that are left out from the lowest rank and counted in `omitted`. The embedding model is loaded by the first search of a server and stays loaded while the server runs.


## Agent skill

`basamento skill` prints a skill for an agent: when to search the collections, how to write a good question, how to cite the passages in an answer, and how to set a collection up and measure which settings answer its questions best. Save the output where your agent reads its skills, for example as a `SKILL.md` file.

After the frontmatter, the skill prints one line that names the version of `basamento` it came from, `Basamento 0.1.0-beta.2`, so that a saved copy can be told apart from the one the program now prints.

- `--references` also prints the reference files, one after another, each under a `=== references/NAME ===` line: `setup.md` (starting a collection and what needs your consent), `settings.md` (each setting that can be swapped, with what a change costs) and `evaluate.md` (writing the questions, the matrix and reading its table).
- `--list` prints only the names of the reference files, one per line, and nothing else. It cannot be combined with `--references`.

```sh
basamento skill > SKILL.md          # the skill alone
basamento skill --references        # the skill and its reference files
basamento skill --list              # setup.md, settings.md, evaluate.md
```

## Config

`basamento config` prints the settings the collection resolves to, as TOML text; `basamento config --json` prints the same settings as one JSON object. Reading the printed TOML back gives the same settings. `--env NAME` prints the settings of an environment (see [Configuration](config.md)).
