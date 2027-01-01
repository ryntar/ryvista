# Plan of the first version

Written 2027-01-01, before anything was built. Steps 1 to 5 are done. Of step 6 only the release
is open: the measurements, also those of Kibana, are in the README, and the checks on GitHub pass on the three systems.

Added the same day, before the release: saved searches and dashboards, CSV and JSON files, the documents before and after one,
dashboards, suggestions in the query, a console that only reads, the overview of the database, and the desktop window.

Added after that: more kinds of panels, fields to choose from, other indices and earlier times on a dashboard, sorting by any field,
numbers about a field, documents beside each other, ES|QL, alerts, changes in the database where they are switched on, and maps.
Where this differs from the text below, which is as it was written at first, the README is right.

**Promise.** See the logs in your Elasticsearch in a minute: one file, 64 MB of memory, nothing you can break.

**For whom.** Developers and administrators who have Elasticsearch 7, 8 or 9, or Ryntar, and want to look at documents
without running Kibana.

**Terms.** Apache 2.0, written from scratch. No code, icons or texts of Kibana: its licences do
not allow them under Apache 2.0.

## What the first version does

1. **Connect.** One or more databases in a config file or by flags, Elasticsearch and Ryntar alike.
2. **Search.** Choose an index, alias or data stream, type a query, add filters by clicking a value, choose the time.
3. **See.** A chart of the number of documents over time, the table with columns of your choice, the whole document.
4. **Live.** New documents appear by themselves.
5. **Share.** Query, filters, columns, index and time are all in the address of the page.
6. **Be safe.** Only reading, and a limit on every query.

## What it does not do

Maps, machine learning, security analytics, APM, alerts, reports, user management, index management, Lens-like chart
building, plugins. Whoever needs them should run Kibana, which also works with Ryntar.

**The desktop window** (`desktop/`, with Tauri) for macOS, Windows and Linux shows the same page from the same server code inside
the program, and adds an icon, a list of databases and installers. The page is served on a port of this computer that
stays the same (saved views are kept under it) and is given to nobody but the window, which has a key. The version for the
browser stays: a team serves it from one place, and links to what was found work there. Left for later: passwords in
the keychain of the system, more than one window, signed installers.

Later, if people use the first version: questions in plain words with the user's own AI key, Redis keys of Ryntar.

## Screens

| Screen | What is on it |
|---|---|
| Sign-in | Name and password or API key of the database. Skipped when the database has no users |
| Search | Left: fields, with their most frequent values. Top: query, filters, time, live switch. Middle: chart. Below: table |
| Document | All fields as a table or JSON, with buttons "only this value" and "without this value", and its neighbours in time |
| Dashboard | The same index, query, filters and time at the top; below, up to 24 panels |
| Console | Requests on the left, the answer on the right |
| Overview | Health, nodes, and the indices with their size |

## How it is built

* **One program in Rust** (axum, tokio, rustls) for macOS, Linux and Windows, with the page compiled in. On one's own
  computer it opens the browser; on a server the same file serves a team.
* **The page** in TypeScript with a small framework and a small chart library. It loads nothing from the internet.
* **Not an open proxy.** The browser talks to our own short API: list of indices, fields, search, histogram, one document.
  The program builds the requests to the database itself, so a page can never delete or write.
* **Fields** from `_field_caps`, **documents** by `search_after` with a point in time (Elasticsearch 7.10 and later),
  **chart** by `date_histogram`, both with the query string or KQL-like simple filters turned into the query DSL.
* **Live** asks for the newest documents every 2 seconds with an overlap and drops those already shown by `_index` and
  `_id`: documents are often written later than their timestamp says.
* **Limits**: `timeout` in every query, a bounded number of rows and bytes per answer, long answers passed on in parts, and
  the query cancelled in the database when the page is closed.
* **No users of our own.** People sign in with their name of the database, and its permissions apply. The session is
  only in memory. Nothing about the user or the data is sent anywhere.
* **Closed by default**: it listens on `127.0.0.1`. For a database without users, listening elsewhere needs a flag that says
  what it means.

## Steps

| Step | Done when |
|---|---|
| 1. Skeleton | One file starts on the three systems, connects to both databases and lists indices |
| 2. Search and table | Query, filters, time and paging work; the same documents as a direct request to the database |
| 3. Chart and fields | Counts in the chart add up to the total of the query |
| 4. Live and links | No document is lost or shown twice while 1,000 a second are written; a link opens the same view |
| 5. Limits and sign-in | Attempts to write, to reach another address or to overload the database are refused, with tests |
| 6. Measure and release | The targets below are measured beside Kibana on the same machine; README, files for three systems, image |

## Targets to measure

| | Target |
|---|---|
| File | at most 15 MB |
| Memory without load | at most 30 MB |
| Memory with 20 people searching | at most 64 MB, held with a container limit of 64 MB |
| Start until the page answers | under 1 second |

Checked against Elasticsearch 7.17, 8.x and 9.5.7, and the current Ryntar. Memory of the browser is not counted, for Kibana
either, and the README says so.

## Risks

* **Time taken from Ryntar.** Decide after the first release whether to go on.
* **"Like in Kibana" requests.** The list of what it does not do is in the README from the first day.
* **Warnings on macOS and Windows** about an unsigned program. Signing costs money every year; not needed for the image or
  for installing with a package manager.
