# Ryvista

A light view into Elasticsearch and [Ryntar](https://github.com/ryntar/ryntar): search your logs and documents, see them
over time, put them on dashboards and maps, and be told when something is wrong, without running Kibana. One file of 5.4 MB, a few
megabytes of memory, no internet and no server needed. It only reads, unless you allow it to change things.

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

* **Search** an index, a pattern, an alias or a data stream, in the language of Kibana, `level: error and status >= 500`, or in the
  one of Elasticsearch, `level:error AND status:>=500`. Names of fields and their values are suggested as you type.
  A day as `@timestamp: "2027-01-01"` is that day where you are. In any other field with a date it is the day in UTC: write
  `created >= "2027-01-01T00:00:00+06:00"` where the hours matter.
* **Filter** by a click on a value. Every field shows its most frequent values, and of numbers the range, the average and how they
  are spread.
* **Sort** by any field, and put documents beside each other to see where they differ.
* **See** the number of documents over time. Drag over the chart to look closer.
* **Follow** new documents as they are written.
* **Similar messages together**: each kind of message once, with how many there are, so a thousand lines become ten. Show only one
  kind, or hide it.
* **Fields of your own**, worked out from the others with a formula: `took_ms / 1000`, `between(message, "user ", " ")`. Search,
  sort and draw them like the others; nothing in the database changes.
* **Look around** a document: what was written right before and after it, whatever you searched for.
* **Dashboards** of numbers, lines, bars, parts of the whole, heat maps, tables, maps, top values and text: counts, averages, sums,
  percentiles, different values and formulas, as `count(level: error) / count() * 100`, also beside the time before. Fields to choose from stand above them, and a panel can look at
  another index. Ryvista suggests the first panels from the fields of your index.
* **Log files of your computer**: choose a file or a folder, and every line that comes can be searched a moment later.
* **Dashboards from Kibana**: choose the file that Kibana exports, and see what came over and what could not.
* **Maps** of where documents are. The outlines of the countries are in the program; there are no streets.
* **ES|QL**: questions in the language of the database, as a table and a chart.
* **Alerts**: a message on your computer, in Telegram, by mail or to a web address when a number passes a limit,
  for everything together or for each service, host or other value, and then it says which one.
* **Save** what was found as CSV or JSON, up to 100,000 documents a file.
* **Load a file**, CSV, JSON or a log, also packed with gzip: drop it on the page and it becomes an index. This needs the switch for
  changing things, below. In an index that is there its own types count, and a fraction is never made a whole number: such a row is
  left out, and told.
* **Console** for requests of your own, as `GET logs-*/_search`. Only requests that read pass.
* **Overview** of the indices, their size, and the health of the database.
* **Manage** indices, data streams, how long data stays, backups, users and roles, where you switch it on.
* **Through SSH** to a database that only its own server can reach.
* **Share** what you see: a search or a whole dashboard is in the address of the page. Give it a name to find it again
  in your browser or your window, or put it in the config file for everyone.
* Light and dark, on a computer and on a phone, in the browser or in a window of its own.

It works with Elasticsearch 7.10 and later, 8 and 9, and with Ryntar. It has been tried with Elasticsearch
7.17.29, 8.10.0 and 9.5.7, and with Ryntar 1.5.2.

## What it does not do

Streets on maps, reports as PDF, machine learning, security analytics, APM, graphs of the load of the nodes over time. Use Kibana
for those. Ryvista has no code of Kibana, and the two can run beside each other.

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

Ryvista writes nothing into your database, so a dashboard lives in its address. "Saved" at the top keeps addresses under a name: in your
browser, and in the desktop program in a file of its own. To give some to everyone, copy their addresses into the config file:

```toml
[[link]]
name = "Errors of the last day"
view = "https://logs.example.com/#db=logs&index=logs-*&q=level%3Aerror&time=1d"
```

A link is shown only to those who may look into its database. A panel of text holds up to 10,000 letters, and the table of a search
up to 10,000 documents: to see more, narrow the search or save it as a file.

### From Kibana

In Kibana choose the dashboards under "Stack Management", "Saved Objects", and export them with their related objects. In Ryvista open
"Saved", "Bring dashboards from Kibana", and choose that file. Before anything is saved you see for each dashboard how many of
its panels come over, and for each other one why it does not.

What comes over: charts of Lens, of the older editors and of TSVB, with their queries, filters and formulas; texts, maps of documents,
the fields to choose from, and the time. A query means what it meant in Kibana: `message: connection refused` becomes
`message: (connection or refused)`, as one of the words is enough there. Saved searches and questions in ES|QL become saved searches. A chart with several numbers
becomes several panels. What does not: Vega, Timelion and Canvas, moving averages and other numbers made of a row of numbers, ranges,
and filters written as JSON. What comes over and is not quite the same, like a time of its own or a list of values to leave out, is
written below its dashboard, and so is every setting that Ryvista does not know. Nothing you have saved is replaced unless you tick that. Kibana itself is not asked, and the file stays on
your computer.

## Alerts

Search for what should not happen, press "Alert", and choose the limit: the form shows what the number was before, and how often it
would have rung. Ryvista asks the database itself, every 10 seconds to once a day, and tells you once when the limit is passed and once
when it is over. With `by` it watches each value of a field, up to 100 of them, and tells you of each that passes the limit or comes
back, also of one that is no longer among the hundred largest; with `less_than` also one that had documents in the last day and has none now, like a service that went silent, and that one rings
until it is back. When a field has more than 100 values, `less_than` and formulas look at the 100 with the most documents, and the page says so. When
you change what an alert measures while it rings, people are told that, and it begins anew. When there is nothing to measure any longer, the message says that, and not that it is over. After three checks that
failed it tells you that nobody is watching. An alert whose index or field does not exist is marked on the page, and once in the output
of the program.

A message that does not arrive is sent again for a day, also after a restart, and by mail to each address for itself. What happened in the meantime comes with it, in order and with its time; where there is no room for
all of it, the newest is told and the number of the others. An address that takes a message and says nothing for a minute gets it once
more and not again. What goes to a web address has an `id`, which is the same when the same message comes twice. Names
out of documents are shortened and cannot call a whole channel (`@everyone`) or hide a link.

In the desktop program you set alerts up in the window. They are checked while it is open; on a Mac it stays open when you close its
window, until you quit it. After a start an alert waits until you have signed in, if the database has users. Alerts and the
tokens and passwords of where they go are kept in a file only you can read, and the page never gets a token back.

On a server they stand in the config file, and the page only shows them. With `state = "/var/lib/ryvista/files.json"` at the top, Ryvista
writes beside it, into `files.alerts`, what it has told already, and does not tell it again after a restart:

```toml
[[alert]]
name = "Many errors"
database = "logs"                  # it needs a user in this file, or no users at all
index = "logs-*"
query = "level:error"
more_than = 100                    # or less_than
last = "5m"
every = "1m"                       # this is the default
send = ["team"]
# by = "service"                  # each service for itself, and the message says which one
# measure = "p95", field = "took_ms" (count, avg, sum, min, max, unique, p50, p99); time_field = "@timestamp"
# time_zone = "Europe/Berlin"        # of the times written in the query; without it they are UTC
# measure = "count(level: error) / count() * 100"

[[send]]
name = "team"
kind = "telegram"                  # a bot of your own, from @BotFather
chat = "-100123456"
token_file = "/etc/ryvista/token"

[[send]]
name = "mail"
kind = "mail"
server = "smtp.example.com"
port = 465
security = "tls"                   # or "starttls", "none"
user = "alerts@example.com"
password_file = "/etc/ryvista/mail"
from = "alerts@example.com"
to = "ann@example.com, ben@example.com"

[[send]]
name = "chat"
kind = "web"                       # Slack, Mattermost, Discord, or anything that takes JSON
url_file = "/etc/ryvista/hook"
```

## Following log files

Without a program that collects logs: Ryvista reads the files itself. In its window open "Log files" and choose a file, a folder, or write a
name with a star, like `/var/log/*.log`. You see what the first lines become before anything is written. JSON in lines keeps its fields; of other lines
Ryvista finds the time and the level, a stack trace stays with the line it belongs to, and the lines of a web server get the address, the path and
the status. Files that are packed, and folders inside of the folder, are left out.

* A file that gets another name, or is copied and emptied, is read to its end, and the new one goes on. So are files that had the name
  in between, when the new name only adds a number or a time: `a.log.1`, `a.log-20270101`, `a.2027-01-01.log`. Behind a link this is
  looked for where the file itself is.
* When a file is shortened, it is read from its beginning and its lines keep their places, so none is there twice. When its beginning is
  cut off, Ryvista goes on behind the last line it knows, if that is in the last MiB. A file changed in any other way is a new one.
* Each line is there once, also after Ryvista or the database was stopped in the middle of it. What is written while Ryvista is closed is
  read at the next start. Lost is only what is deleted or packed before Ryvista has read it.
* When the index takes nothing, because it is closed or a name has no index to write into, the lines wait, and the page says why.
* Only one Ryvista at a time reads the files of one list: a second one says so, and goes on when the first one ends.
* A line the index does not take as it is, because a field has another type there, can still be found as text.
* Documents can be kept for some days only. Then those from these files are deleted when they are older, and no others: a document
  has the path in `ryvista.follow`, and in `ryvista.source` a number of this Ryvista, as another computer may have the same path.
* When the file in which Ryvista keeps how far it has read is broken, it is set aside as `….broken`, and only what comes from then on is read:
  Ryvista says so, as all the lines before would be there twice. To read them all the same, choose "Read from the beginning again", or on a
  server follow the files into a new index.
* A link is followed when root, the owner of the file it leads to, or the user of Ryvista made it. This goes for each link on the way,
  those to folders too. Any other one is left out and told, as
  whoever may write into the folder could have files shown that only Ryvista can read.
* Letters have to be UTF-8. Ryvista tells when they are not.
* A whole number that is too long for the database, beyond 9,223,372,036,854,775,807, is kept as text with all its digits.

On a server the files stand in the config file, and the page shows how far they are, to everyone who is signed in, with the names of the
files:

```toml
state = "/var/lib/ryvista/files.json"   # at the top: Ryvista writes there how far it has read

[[follow]]
database = "shop"                       # its user has to be allowed to make the index and to write into it
path = "/var/log/shop/*.log"
index = "logs-shop"
keep = "30d"                            # for ever, when it is left out
# only_new = true                       # leaves out what was in the files before
```

## Changing things in the database

This is switched off until you switch it on for a database: in the desktop program when you add or change it, elsewhere with
`manage = true` in its entry or with `--manage`. On a server only people who signed in to the database themselves can use it, nobody
through `open_to_all` or the user of the config file. Then there is a page "Manage": make, close and delete indices, give them other names, decide
how long data stays, back up and bring back, and manage users and roles. The account of the database decides what is really allowed.

Each change is for one thing with its whole name, never for a pattern. What cannot be undone asks you to type the name first. A backup
comes back under new names, beside what is there, and without the policy it had: the policy could delete at once what was just brought back. A data stream keeps the time its data stays, and
the database may delete what is older within minutes: the page says so before you begin.

## In a window of its own

The desktop program for macOS, Windows and Linux shows the same page in a window and keeps a list of your databases, so there is
nothing to start and no address to remember. It is small, because it uses the browser the system has anyway (WebKit, WebView2,
WebKitGTK): the installer for Windows has 3.4 MB, the one for a Mac 4.0 MB (about 8 MB for both kinds of processors). Only the AppImage for Linux, which brings that browser
with it, has 82 MB. Files go to your folder Downloads.

```bash
cd desktop && npx @tauri-apps/cli@2.13.1 build
```

This makes a `.dmg`, an installer for Windows, or a `.deb` and an AppImage: the one for the system you run it on. On Linux it needs
`libwebkit2gtk-4.1-dev`, `librsvg2-dev` and `patchelf`. The installers are not signed with a paid certificate: macOS asks you to allow
the program once in System Settings, Privacy & Security, and Windows shows a warning with "More info", "Run anyway".

New versions come by themselves. The program asks GitHub four times a day, loads a new one while you work, and shows "Restart to
update": one press, and the window opens again where it was. On a Mac a new version also comes when you quit, and the AppImage has it
with the next start. The package for Debian asks for your password. Only versions signed with the key of this project are taken. The
question to GitHub says nothing about you or your databases, and you can switch it off under "Databases". Where there is no internet,
nothing else changes. The program for the browser and the server does not change itself.

The list has names, addresses and the paths of certificates, never a password: you sign in after each start. When the file of the list,
of the alerts or of what you have saved is broken, it is set aside as `….broken`, and the window says so. The page inside is
served on this computer only, and only to the window: other programs and other users of the computer are refused.

## Signing in

When the database has users, people sign in with their own name and password or an API key of the database, and see what that
account may see. Ryvista has no users of its own. It keeps a sign-in only in memory and sends nothing to anyone but
your database (the desktop program asks GitHub for new versions, see above). A sign-in ends when you close the browser, and after 12 hours without a request. Wrong passwords
make the next try wait. A second cookie, kept for 30 days, says only that this browser has signed in before: so nobody who guesses
at your name keeps you out.

A role that may read is enough: `read` and `view_index_metadata` on the indices.

## Through a server, by SSH

A database that can only be reached from its server needs no open port. In the form of the database open "It is reached through a
server, by SSH" and write `user@server`, `user@server:2222` or a name from your `~/.ssh/config`. The address of the database is then
as that server sees it, often `http://localhost:9200`.

Ryvista starts the `ssh` of your system, with your keys, your settings and the servers you know, and keeps none of them. When the
connection breaks, the next request opens a new one. When Ryvista ends, the tunnel ends too.

* Nobody is asked for anything: the key has to be in the agent of ssh or without a passphrase, and you have to have been on the server
  once, so that its own key is known. Otherwise Ryvista says what ssh said. This goes for a server in between (`ProxyJump`) too. On a
  server for others the page says only that the database cannot be reached, and the reason is in the output of Ryvista.
* Other users of your computer cannot use the tunnel. On Windows they can: there it is a port, as with every tunnel of ssh, and with
  an address of numbers and `https` the certificate has to be for `127.0.0.1` too.
* After a failure it waits before the next try, up to a minute: servers shut out who knocks too often. Saving the database in the
  list tries at once.

In the config file it is `ssh = "user@server"` in the entry of a database, and on the command line
`ryvista --ssh user@server http://localhost:9200`. The Docker image has no `ssh` in it.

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

With a proxy on the same computer, `listen = "127.0.0.1:5602"` is enough, and **`url` is needed there too**: it is how Ryvista knows
that other people come. Where several run on one host, each needs its own, or signing in to one signs you out of the other. Without it Ryvista is for the one who sits at this computer, may ask for no sign-in, and refuses requests
that came through a proxy. It knows them by the headers that proxies add; one that adds none cannot be recognised, so always set `url`.

A database entry can have `user` with `password_file`, or `api_key_file`. Then everyone who opens the page reads with that
account.

Ryvista refuses to show a database that needs no sign-in to everyone who reaches the address, unless you say
`open_to_all = true` (`--open-to-all`). Do that only where everyone on the network may read everything.

`no_console = true` (`--no-console`) leaves out the console.

`ryvista --help` lists the options.

## What it cannot break

* The page talks to a short API of Ryvista, never to the database itself. Ryvista writes the requests to the database, and
  all of them only read, except those of the page "Manage" where you switched it on.
* The console is the one place where people write requests themselves. It has a list of what may be asked, all of it
  reading; everything else is refused before it reaches the database. What people may see is still up to their account there.
* Every search has limits: 20 seconds in the database, 500 documents and 32 MB an answer, 10,000 letters and 100 stars in a
  query, and 1,000 stars in all that is asked at once. Searches of the console have the same time and size, and can ask the database for more work than the other pages do. For a question in
  ES|QL the database has no limit of time: after 22 seconds Ryvista hangs up, and the database stops it.
* Each database gets at most 64 requests at a time, and 16 of one account; the others wait for their turn. Who takes nothing of an
  answer for 20 seconds loses it, and the place is free again.
* Documents of a followed log file are deleted only after the time you chose, and a shorter time only after you saw how many go.
* When you close the page, its search is cancelled in the database too.
* The page loads nothing from the internet, and other websites in your browser cannot use Ryvista.

## Measured

On a Mac mini (M-series, 16 GB), 2027-01-01, with 100,000 log documents:

| | |
|---|---|
| The program | 5.4 MB on macOS and on Linux |
| The Docker image | 9.1 MB |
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
| Image, as `docker images` shows it | 9.1 MB | 2.5 GB |

Kibana had a limit of 2 GB and its default settings, without sign-in. It does far more than Ryvista, and this is the price of it;
with less memory allowed it may use less. Other programs were running on the machine, so look at the ratio more than at
the milliseconds. `scripts/compare.py` is the test.

## License

Apache License 2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The licences of the libraries in it are in
[THIRD-PARTY.md](THIRD-PARTY.md). Ryvista is not affiliated with Elastic.
