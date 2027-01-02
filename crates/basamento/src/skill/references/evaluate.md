# Measuring a collection

`eval` tells whether a change made search better or worse, from numbers. It reads questions from `eval/qa.jsonl` in the collection and changes nothing: it does not sync, and it does not write the index. Run `basamento sync` first, so the numbers come from the current notes.

## Writing `eval/qa.jsonl`

One JSON object per line. Each question is real: something the user actually wants to know, and the place in their files where the answer is.

```json
{"query": "how often do I check the balance", "expected_sources": [{"path": "notes/scale.md", "heading": "Calibration"}]}
```

- `query` is the question, in the words the user would type.
- `expected_sources` lists the places that should answer it. `path` is relative to the collection.
- `heading` is text that the heading path of the answer must contain, for Markdown and text files. `page` is the page number, for a PDF. Use one of them to narrow the expected place.
- A question may also take `where`, the same conditions as `query --where`. Only the passages that meet them are searched, so the expected source must be among them.

Check every annotation against the file yourself: the path exists, the heading or page is where the answer is. A wrong annotation makes a correct search look like a failure.

Aim for at least 30 questions. With fewer, the table says the comparison is weak.

## The holdout

Set some questions aside in a second file, such as `eval/holdout.jsonl`, to confirm the choice. Do not tune on them: never change a setting because of a holdout result, and never write a holdout question after seeing the settings it favours. Measure it once, after the choice, with:

```sh
basamento eval --set eval/holdout.jsonl
```

## Running eval

```sh
basamento eval                 # recall@k, MRR and nDCG@k for each search mode
basamento eval --k 10          # cutoff: how many results count (default 5)
basamento eval --failures      # the questions whose source hybrid search missed
basamento eval --json          # the same numbers as one JSON document
```

The text starts with the model, the passage settings and the number of passages, because two reports with different ones are not comparable. `questions` counts the lines, `answered` those with an expected source in the index, and `not in the index` those whose sources are all missing. The last two are left out of the means.

## Telling a search failure from a wrong annotation

`eval --failures` lists each missed question with the sources it expected and the files that came back instead. Read each one:

- The returned file answers the question, and the annotation names another place: the annotation is wrong. Fix `eval/qa.jsonl`.
- The expected passage is in the file but was not returned: a search failure. Change `retrieve` or `chunk` and measure again.
- The expected file is not in the index: run `basamento sync`, or check `.ragignore` and `source`.

Fix the annotations before tuning anything.

## The matrix

Put the values to compare in `basamento.toml`, one key per setting of `chunk`, `embed`, `retrieve` or `parse`, written as `"section.key"`:

```toml
[eval.matrix]
"chunk.strategy" = ["markdown", "fixed"]
"retrieve.alpha" = [0.3, 0.5, 0.7]
```

```sh
basamento eval --matrix
```

The command measures every valid combination over the same questions. Before it starts, it prints how many combinations there are, which chunking and embedding settings are computed once and reused, and the estimated tokens to embed. It also lists each catalogue model file that is not on the machine yet, with its size, because the first use downloads it. A combination that the settings check refuses is listed with its reason and not run. It needs the collection in sync.

Ask the user before it starts when it downloads a model or runs a command, and when a remote `[embed]` provider sends text. More than 64 combinations need `--max-combinations N`.

Each combination is built in a temporary index under `.basamento/matrix/`. The collection's own index does not change, and the folder is removed when the run completes. An interrupted run carries on from the finished combinations when the same matrix is run again.

## Reading the table

- The table is ordered by nDCG@k, then recall@k.
- `tied` means the row's nDCG@k cannot be told apart from the first row (a paired bootstrap over the questions, 95 %, fixed seed). A tied row is not better.
- The winner is the first row in table order among the tied rows whose median query time is at most twice the fastest tied median. A copied row never wins, and a row without a measured time neither sets the reference nor wins while a measured tied row exists; with no measured tied row the first tied row wins.
- With fewer than 30 questions the table says the comparison is weak.
- Query times depend on the machine. Compare times only from one machine, and say so when you report them.
- Recall is the share of expected sources found in the first k results. MRR is the mean of 1 divided by the rank of the first relevant result. nDCG rewards relevant results that rank higher.

To keep the winner, add `--write`: it saves the winner's settings into `basamento.toml`, keeping the comments. Use it only when the user agrees. With fewer than 30 questions `--write` refuses: it prints the table, leaves `basamento.toml` unchanged and exits 1; add `--force` to write anyway. `--json` prints every row, with `json_version`, `k`, `questions`, `weak`, `written`, `invalid` and `combinations`.

Then confirm the choice on the holdout: `basamento eval --set eval/holdout.jsonl`.

## Guided comparison

On a terminal, `basamento eval --guide` lets the user pick what to compare without writing `[eval.matrix]` by hand:

- It counts the questions first (with none it starts the add-questions assistant; with fewer than 30 it warns that the comparison will be weak and offers to add more).
- It asks which axes and values to compare (how files are cut, search mode, second pass, embedding model) with short plain descriptions and download sizes where applicable (no technical jargon or measuring machine in option lists), echoes only the chosen names, wraps text between words to the terminal width, shows the combination count, and keeps the limit of 64.
- It runs the same measurement as `eval --matrix`, prints the same table (each row's settings above its figures when the table is wider than the terminal), and adds a plain summary naming the winner, explaining `tied`, listing what changes against the current recipe, and noting the measured second-pass time and machine once when the winner uses the second pass.
- Under 30 questions it refuses to save the winner and does not offer `--force`. Afterwards it offers to keep `[eval.matrix]` in `basamento.toml` (default no) and prints the `eval --matrix` comparison hint once at the end.
- Without a terminal it stops and names `eval --matrix`; agents should use `[eval.matrix]` and `basamento eval --matrix`.
