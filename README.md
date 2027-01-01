# Basamento

![Basamento](https://raw.githubusercontent.com/UniverLab/.github/main/assets/banner-basamento.svg)

## What it is

Basamento is a declarative RAG engine. RAG (retrieval-augmented generation) is a search that finds the passages a question needs and hands them to a model to answer from. "Declarative" means that the whole pipeline is described in one file, `basamento.toml`: the PDF reader, the chunking (how the text is cut into passages), the embedding model (the program that turns text into vectors, so that passages with similar meaning can be matched), the store where the index lives, the retrieval (how a question is matched to passages) and an optional second pass that reorders the results. You swap any of these pieces by editing that file. You then measure each recipe, that is, each combination of pieces, with your own questions, and take the winner wherever you need it, from the terminal or from an AI agent.

**Beta.** The current version is 0.1.0-beta.2. Commands and settings can still change before 0.1.0.

## Why I am building it

For my master's thesis I had to screen hundreds of scientific papers, at the level of an astronomer and far outside my field. A local RAG I found got me only halfway: papers came and went, and each time it had to index again; cutting the text into pieces broke the ideas across them.

So I built one inside Canopy, with a watcher that follows the folder, semantic chunking (cutting by meaning rather than by length) and a PDF reader. It worked for the screening, but I never knew whether it was the best option.

The same thing happens elsewhere: in business applications, document management and customer support. A RAG is built for one case, with the ideas at hand, and stays that way. The cost is building each different architecture and measuring it: to compare two, you have to build each one, a project each.

A RAG is a pipeline of connected parts, and Basamento lets you swap or extend them. It is agnostic and declarative: a light command line that you can use locally, behind a web flow or in a support assistant, and it arrives with something you can verify and iterate on.

I call it Basamento, the Spanish word for the basement rock that lies under all the others: the base of everything. When it is ready, it will replace the RAG in Canopy.

## Compare recipes

A recipe is one set of pieces. You list the values to try under `[eval.matrix]` in `basamento.toml`, and `basamento eval --matrix` measures every combination with your own questions. This is a real run over this repository's five reference pages, with 32 questions I wrote:

```toml
[eval.matrix]
"chunk.strategy" = ["markdown", "fixed"]
"retrieve.mode" = ["words", "meaning", "hybrid"]
```

```text
    settings                                                                 R@5      MRR   nDCG@5  tied    p50 ms    p95 ms  passages index bytes
    chunk.strategy=markdown retrieve.mode=hybrid parse.pdf=pdf-extract     0.844    0.660    0.706   yes       1.7       2.1        89     2039808
*   chunk.strategy=markdown retrieve.mode=meaning parse.pdf=pdf-extract    0.875    0.636    0.697   yes       1.5       1.6        89     2039808
    chunk.strategy=fixed retrieve.mode=hybrid parse.pdf=pdf-extract        0.812    0.646    0.688   yes       1.5       1.8        59     1986560
    chunk.strategy=markdown retrieve.mode=words parse.pdf=pdf-extract      0.844    0.620    0.675   yes       0.8       1.1        89     2039808
    chunk.strategy=fixed retrieve.mode=meaning parse.pdf=pdf-extract       0.812    0.575    0.634   yes       1.3       1.6        59     1986560
    chunk.strategy=fixed retrieve.mode=words parse.pdf=pdf-extract         0.812    0.536    0.606    no       0.9       1.0        59     1986560
```

`tied` means the data cannot tell that row apart from the first one. The winner (`*`) is the first row in table order among the tied rows whose median query time is at most twice the fastest tied median. A copied row never wins, and a row without a measured time never wins while a measured tied row exists (with no measured tied time the first tied row wins); rows keep the table's order. With so few questions and pages most rows tie, so run it on your own documents and questions, since query times also depend on the machine.

## Use it in seven steps

1. **Install.** On Linux and macOS (Apple silicon):

   ```sh
   curl -fsSL https://github.com/UniverLab/basamento/releases/latest/download/install.sh | sh
   ```

   On Windows, in PowerShell:

   ```powershell
   irm https://github.com/UniverLab/basamento/releases/latest/download/install.ps1 | iex
   ```

   With Rust: `cargo install basamento --version 0.1.0-beta.2`. You should see the version when you run `basamento --version`.

2. **Start a collection.** Go to a folder of your files and run:

   ```sh
   cd my-notes
   basamento setup
   ```

   On a terminal this runs the setup wizard: it asks 6 short recipe questions one per screen with the step counter in each prompt (`1/6 ...`), where `Speed` or `Quality` decides the second pass, each option fits in 80 columns, and prompts and options wrap between words down to 45 columns. It then shows a summary in words (what is read, which model runs where, what is downloaded, whether the second pass is on, whether text leaves the machine, and measured costs for what was chosen), prints the `eval --matrix` comparison hint once, and asks to confirm. Esc or Ctrl-C leaves the folder untouched. After writing, it says which model the collection uses and why in two short lines, once, and offers to sync now (the sync does not repeat those lines) and, only after syncing, to ask a first question. When the folder has no matching files yet (or only excluded ones), it finishes with one line naming the chosen file types and `basamento sync`, without offering to sync or ask a question. Scripts and existing folders are unchanged: pipe the output, pass `--name`, or pass `--yes` to write the default settings at once (`basamento setup --yes`). To change the recipe of an existing collection later with the same wizard, run `basamento recipe` (accepting every preselection leaves `basamento.toml` unchanged).

   You should see the name of the collection (the folder's name, unless you pass `--name`) and the next step, `basamento sync`. Two things are written: `basamento.toml`, the settings with their defaults, and a `.basamento/` folder for the index. Two more lines say which model the collection uses and why: the embedding model and the second pass, each with where it runs and whether it is the default or set in `basamento.toml`.

3. **Index the files.** Run:

   ```sh
   basamento sync
   ```

   The first sync says which model the collection uses and why (the embedding model and the second pass, as `setup` does), then downloads the model and its tokenizer (`intfloat/multilingual-e5-small`, about 464.7 MB) before any file is read. It prints what it fetches, from where and how big it is, shows advancing download progress (an updating line on a terminal, or a line at most every ten per cent without one), then shows progress on stderr while it reads the Markdown (plain text with simple markup such as headings), text and PDF files. It ends with one line: how many files changed, how many passages were embedded, the size of the index and which files were skipped, and why.

4. **Write your questions.** Run `basamento eval --add-questions`: it asks for a question, shows up to 8 passages that might answer it, and lets you pick the ones that do (their numbers like `1,3`), name a file instead, say `none` to keep the question without an expected source, or `skip` to leave it out. An empty question ends. Each accepted question is appended to `eval/qa.jsonl` at once, and after each one it shows the count and how many are missing to reach 30. Write each question in your own words, not copied from the passage. The file holds one question per line, each naming the source that holds its answer: a file and a heading, or a page for a PDF. For example:

   ```json
   {"query": "how often do I check the balance", "expected_sources": [{"path": "notes/scale.md", "heading": "Calibration"}]}
   ```

5. **Compare the recipes.** On a terminal, run `basamento eval --guide` to pick what to compare with their costs, run the matrix, see a plain summary of the winner (or that all combinations are tied, with none better) and what `tied` means, and optionally save the winner and `[eval.matrix]` (with fewer than 30 questions it refuses to save the winner and does not offer `--force`). Or add the values to try to `basamento.toml` yourself:

   ```toml
   [eval.matrix]
   "chunk.strategy" = ["markdown", "fixed"]
   "retrieve.mode" = ["words", "hybrid"]
   ```

   Run:

   ```sh
   basamento eval --matrix --write
   ```

   It measures the combinations listed under `[eval.matrix]` (see [Compare recipes](#compare-recipes)) and, with `--write`, saves the winner into `basamento.toml`. With fewer than 30 questions `--write` refuses and exits 1, leaving the file unchanged; I add `--force` when I trust the comparison anyway. Without `[eval.matrix]` it measures the current recipe only and says so. The settings and the measures are explained in [commands](docs/reference/commands.md) and [configuration](docs/reference/config.md).

6. **Ask a question or connect an agent.** Run:

   ```sh
   basamento query "how often to check the scale"
   ```

   You should see the passages that answer it, most relevant first. Each shows its file, its lines (or its pages, for a PDF) and its text, for example `notes/scale.md, lines 5-7`. Search by words and by meaning are combined by default; `--mode words` or `--mode meaning` uses one of them.

   An agent reads your collections through MCP (Model Context Protocol, the standard way for an agent to call tools). Print the entry for your client and paste it into the client's settings:

   ```sh
   basamento mcp --config claude
   ```

   You should see one line saying where the entry goes (`Claude Code: run this once, in any folder.`), then the command to run: `claude mcp add basamento -- basamento mcp`. The command writes nothing itself; you run it once.

   The agent then has three tools: `collections` lists your collections, `search` answers a question from them with the passages and where they come from, and `sync` brings a collection up to date. To teach the agent when to search, how to cite, and how to set a collection up and measure which recipe answers its questions best, print the skill with `basamento skill`.

7. **Move a recipe to production.** Set the production source and store in `basamento.toml` under `[env.prod]`, build its index with `basamento sync --env prod`, and check how much its answers change with:

   ```sh
   basamento eval --compare local prod
   ```

   `local` names the settings outside any environment. The environments are described in [configuration](docs/reference/config.md) and the commands in [commands](docs/reference/commands.md).

The full reference is in [docs/reference](docs/reference): [commands](docs/reference/commands.md), [configuration](docs/reference/config.md), [JSON output](docs/reference/json.md) and [errors](docs/reference/errors.md).

## What leaves the machine

By default, nothing leaves your machine except the downloads Basamento makes:

- the embedding model with its tokenizer (`intfloat/multilingual-e5-small`, about 464.7 MB; the tokenizer is the file that splits text into the pieces the model reads), from Hugging Face, on the first `sync`;
- on Linux, the ONNX Runtime library (the engine that runs the model on your processor), about 7.7 MB, which the same first `sync` fetches;
- the second-pass model for `rerank` (an optional step that reads the best results again to reorder them), about 465.3 MB, only if you turn `rerank` on.

Each download is checked against a pinned SHA-256 value (a fingerprint of the exact file, fixed in advance), and a file that fails the check is deleted. After that, no network is needed.

A remote embedding service (OpenAI or Ollama on another machine) and the cloud sources (S3, R2, Azure Blob, Google Drive) send your text, or read your files, only when you configure them. `sync` asks before it sends text to a new host.

## Limits

- I tested on Linux x86_64.
- I ran local folders, SQLite, Postgres with pgvector and Qdrant against real servers.
- I ran Google Drive, S3, R2, Azure Blob and the OpenAI embedding provider only against imitations or in memory, not against real accounts.
- Scanned PDFs and other formats need a command you choose (for example Tesseract, Docling or RapidOCR). Those commands are examples, and I have not tested them.
- In two-column PDFs the lines of the two columns can be mixed in one passage.
- Basamento does not search source code.

## Project

Basamento has two crates: `basamento-core`, the library that holds all the behaviour, and `basamento`, the command line and the MCP server, which only parse arguments and print.

## Contributing

Every change is judged by `scripts/gates.sh` (lints, coverage, proofs, architecture, guards). See [contributing/gates.md](contributing/gates.md) for what each check protects and how to run it alone.

## License

[Apache-2.0](LICENSE).
