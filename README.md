# Ryvista

A light view into Elasticsearch and [Ryntar](https://github.com/ryntar/ryntar): search your logs and documents, see them
over time, follow new ones and put them on a dashboard, without running Kibana. One file of 3.5 MB, a few megabytes of
memory, and it can only read.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/dark.jpg">
  <img src="docs/img/light.jpg" alt="Ryvista: a search for a word, its documents over the last 24 hours as a chart, and below them the table">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/dashboard-dark.jpg">
  <img src="docs/img/dashboard-light.jpg" alt="A dashboard: four numbers, documents by level as bars over the last 24 hours, the 95th percentile of the time taken for each service as lines, and documents by service">
</picture>

**In development.** There is no release yet: build it from source, as below.

## What it does

* **Search** an index, a pattern, an alias or a data stream with the query language of Elasticsearch:
  `timeout`, `level:error AND status:>=500`, `"card expired"`. Names of fields and their values are suggested as you type.
* **Filter** by a click on a value. Every field shows its most frequent values.
* **See** the number of documents over time. Drag over the chart to look closer.
* **Follow** new documents as they are written.
* **Look around** a document: what was written right before and after it, whatever you searched for.
* **Dashboards** of lines, bars, top values and numbers: counts, averages, sums, percentiles, different values. Ryvista
  suggests the first panels from the fields of your index.
* **Save** what was found as CSV or JSON, up to 100,000 documents a file.
* **Console** for requests of your own, as `GET logs-*/_search`. Only requests that read pass.
* **Overview** of the indices, their size, and the health of the database.
* **Share** what you see: a search or a whole dashboard is in the address of the page. Give it a name to find it again
  in your browser, or put it in the config file for everyone.
* Light and dark, on a computer and on a phone, in the browser or in a window of its own.

It works with Elasticsearch 7.10 and later, 8 and 9, and with Ryntar. It has been tried with Elasticsearch
7.17.29, 8.10.0 and 9.5.7, and with Ryntar 1.5.2.

## What it does not do

Maps, alerts, reports, machine learning, security analytics, APM, and managing indices or users. Use Kibana for
those. Ryvista has no code of Kibana, and the two can run beside each other.

## Build and start

You need Rust (1.100 was used) and Node.js 22.18 or later.

```bash
git clone https://github.com/ryntar/ryvista && cd ryvista
(cd web && npm ci && npm run build)
cargo build --release
./target/release/ryvista http://localhost:9200
```

It opens the browser at `http://127.0.0.1:5602`. Several databases can have names:

```bash
ryvista logs=https://10.0.0.5:9200 shop=http://localhost:9200
```

## Dashboards and saved searches

Ryvista writes nothing into your database, so a dashboard lives in its address. "Saved" at the top keeps addresses under a name in your
browser. To give some to everyone, copy their addresses into the config file:

```toml
[[link]]
name = "Errors of the last day"
view = "https://logs.example.com/#db=logs&index=logs-*&q=level%3Aerror&time=1d"
```

## In a window of its own

The desktop program for macOS, Windows and Linux shows the same page in a window and keeps a list of your databases, so there is
nothing to start and no address to remember. It is small, because it uses the browser the system has anyway (WebKit, WebView2,
WebKitGTK): the installer for Windows has 2.4 MB, the one for a Mac 2.8 MB. Only the AppImage for Linux, which brings that browser
with it, has over 100 MB. Files go to your folder Downloads.

```bash
cd desktop && npx @tauri-apps/cli@2.13.1 build
```

This makes a `.dmg`, an installer for Windows, or a `.deb` and an AppImage: the one for the system you run it on. On Linux it needs
`libwebkit2gtk-4.1-dev`, `librsvg2-dev` and `patchelf`. The installers are not signed with a paid certificate: macOS asks you to allow
the program once in System Settings, Privacy & Security, and Windows shows a warning with "More info", "Run anyway".

The list has names, addresses and the paths of certificates, never a password: you sign in after each start. The page inside is
served on this computer only, and only to the window: other programs and other users of the computer are refused.

## Signing in

When the database has users, people sign in with their own name and password or an API key of the database, and see what that
account may see. Ryvista has no users of its own. It keeps a sign-in only in memory and sends nothing to anyone but
your database.

A role that may read is enough: `read` and `view_index_metadata` on the indices.

## On a server

By default only your own computer can reach Ryvista. To serve a team, put it behind a proxy with HTTPS and describe it in a
file, `ryvista --config ryvista.toml --no-browser`:

```toml
listen = "0.0.0.0:5602"
url = "https://logs.example.com"   # the address people open

[[database]]
name = "logs"
url = "https://10.0.0.5:9200"
ca_cert = "/etc/ryvista/ca.pem"    # when the certificate is your own

[[database]]
name = "shop"
url = "http://10.0.0.6:9200"
```

A database entry can have `user` with `password_file`, or `api_key_file`. Then everyone who opens the page reads with that
account.

Ryvista refuses to show a database that needs no sign-in to everyone who reaches the address, unless you say
`open_to_all = true` (`--open-to-all`). Do that only where everyone on the network may read everything.

`no_console = true` (`--no-console`) leaves out the console.

`ryvista --help` lists the options.

## What it cannot break

* The page talks to a short API of Ryvista, never to the database itself. Ryvista writes the requests to the database, and
  all of them only read.
* The console is the one place where people write requests themselves. It has a list of what may be asked, all of it
  reading; everything else is refused before it reaches the database. What people may see is still up to their account there.
* Every search has limits: 20 seconds in the database, 500 documents and 32 MB an answer, 64 requests at a time. A request
  of the console has the same time and size, and can ask the database for more work than the other pages do.
* When you close the page, its search is cancelled in the database too.
* The page loads nothing from the internet, and other websites in your browser cannot use Ryvista.

## Measured

On a Mac mini (M-series, 16 GB), 2027-01-01, with 100,000 log documents:

| | |
|---|---|
| The program | 3.5 MB on macOS, 3.6 MB on Linux |
| The Docker image | 6 MB |
| From start to the first page | 13 ms (the very first start 0.4 s) |
| Memory in a container, nobody there | 1 MB |
| Memory in a container, 20 people searching and opening dashboards without a pause | at most 7.4 MB with Elasticsearch 9.5.7 and with Ryntar 1.5.2 |
| Memory in a container, 300 stalled downloads at once | 22 MB |

Memory is what `docker stats` shows, in a container with a limit of 64 MB; the browser is not counted. Measure it
yourself: `scripts/seed.py` fills a test database and `scripts/load.py` is the 20 people.

The same work through Kibana 9.5.7 on the same machine, with the same Elasticsearch 9.5.7: 20 people open searches without a
pause (the fields, the chart, the newest 500 documents, the top values of a field), the two in turns, twice 12 seconds each.

| | Ryvista | Kibana |
|---|---|---|
| Memory, nobody there | 1 MB | 1.3 GB |
| Memory, 20 people | 5 MB | 1.4 GB |
| Opening a search, median | 183 and 199 ms | 354 and 374 ms |
| Image, as `docker images` shows it | 6 MB | 2.5 GB |

Kibana had a limit of 2 GB and its default settings, without sign-in. It does far more than Ryvista, and this is the price of it;
with less memory allowed it may use less. Other programs were running on the machine, so look at the ratio more than at
the milliseconds. `scripts/compare.py` is the test.

## License

Apache License 2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The licences of the libraries in it are in
[THIRD-PARTY.md](THIRD-PARTY.md). Ryvista is not affiliated with Elastic.
