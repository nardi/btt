<div align="center">

  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg">
    <img src="docs/logo-light.svg" alt="BigTrainTrip" width="180">
  </picture>

  <h2 align="center">
  BigTrainTrip - Plan and price long train trips across Europe and North America
  </h2>

</div>

## Introduction

BigTrainTrip (BTT) is an app for planning a train trip that visits several places. It runs in the browser and as a desktop app. You list the places and how long you want to stay in each. The app picks a journey for every leg, prefers night trains where they save you a hotel, and estimates what the tickets will cost.

1. It plans the whole trip at once. Each leg gets the journey that fits your time windows, your tolerance for changing trains and, if you set one, your bedtime and wake-up time.
2. It shows the alternatives for every leg, so you can swap a journey and see the effect on the rest of the trip.
3. It prices the trip. Prices come from published tariffs and, in the desktop app, from the live prices of booking sites, with a statistical model for everything else. The app can also work out whether an Interrail pass is cheaper than single tickets.
4. It keeps everything on your device. There is no account, and your trips stay on your device unless you share them or pair a second device.

### Web app and desktop app

The [website](https://btt.nardilam.nl/) links to both versions.

- The [web app](https://btt.nardilam.nl/app/) runs in the browser on a computer, a tablet or a phone, and needs no installation. All prices in the web app are estimates. See [Web app](#web-app) for the other differences.
- The desktop app is on the [releases page](https://github.com/nardi/btt/releases). There are installers for Windows, macOS and Linux. They are not signed, so Windows and macOS will ask you to confirm that you want to open them.

To move a trip from one version to the other, save it as a file and import it. See [Sharing a trip](#sharing-a-trip).

### Portable version

The releases page also has a portable archive for each system. It needs no installation and no admin rights, so it can run from a USB stick or from a folder you cannot install into. Unpack the archive and start `BigTrainTrip` (`BigTrainTrip.exe` on Windows).

On first launch, the portable version asks where to keep your data. Next to the app, the trips, travellers and timetable go into a `data` folder beside the app, so you can copy that folder to take everything to another computer. In your user profile, the data stays with your user account, as it does in the installed version.

You can change the choice on the About page, where the setting is called portable mode. The data moves when the app restarts. The old copy stays where it was, so you can switch back at any time.

The installed version has the same setting. Portable mode needs a folder that the app can write to, so it fails in a folder such as `Program Files`.

The web view of the operating system keeps its own cache and cookies in your user profile, for example the cookies of a booking site you opened from the app. The app also keeps a small settings file in your user profile, which records the choice of portable mode. Windows needs the WebView2 runtime, which Windows 11 and recent Windows 10 builds include. The Linux archive needs WebKitGTK 4.1 installed, for example the `libwebkit2gtk-4.1-0` package on Debian and Ubuntu.

### Why?

Booking sites answer one question at a time, such as "when is the next train from Amsterdam to Vienna?". A trip across Europe is a chain of those questions, and the answers depend on each other. A late arrival in one city can make a night train in the next one impossible, and a cheap ticket on the wrong day can cost you a night in a hotel. BTT looks at the chain as a whole, so that you compare complete trips instead of single connections.

## Using the app

A new trip starts with a list of places. Type a city or a station and the app suggests matches, then set the number of nights for each stay. Add travellers if you want prices for more than one adult in second class, and say which discount cards or Interrail passes they own.

The planner then fills in a journey for each leg. The map shows the route, and the itinerary lists the trains, the changes and the time you spend in each place. Open the alternatives of a leg to pick another journey, or change the preferences of the trip to plan again.

The tickets screen shows what you need to buy. It groups the rides that one ticket can cover, links to the booking site that sells each ticket, and shows the live price when the site has one. Prices without a live source are estimates, and the app shows them as a range.

You pick your main currency at the top of the app, and the app shows all prices in it. A price that was converted from another currency is approximate, because the site or the operator charges in its own currency. The desktop app converts with the latest reference rates of the European Central Bank when it can fetch them. The web app and the web viewer convert with fixed rates from `data/fares/tariffs.toml`. The pick stays on the device and is not synchronized.

### Sharing a trip

The share dialog turns a trip into a link, a QR code or a file. Anyone who opens a link or scans the code sees the trip in the [web viewer](https://btt.nardilam.nl/), without installing anything. Without a trip in the link, the same page is the website of BTT. The link holds the whole trip after the `#` sign, so no server ever receives it. Travellers' names and ages are never included.

Long trips make long links. The dialog lets you leave out the alternatives, the price estimates and the names of places to keep the link and the QR code short, and it can write the link in a compact alphabet that halves its length. A file always holds the complete trip.

The trip list can import a `.btt` file as a new trip. The file holds the settings of the trip and the journeys you picked, so a file moves a trip between the desktop app and the web app, or between two devices. Travellers are not in the file, so you add them again in Setup. Files from older versions do not have the settings. The app imports such a file with the default settings and picks the journeys that the file shows.

### Synchronization

You can pair your devices, which then show the same trips and travellers. You can also send a link that lets another person edit a trip or follow its changes. The devices exchange encrypted data through public [Nostr](https://github.com/nostr-protocol/nostr) relays, and BTT connects to them only after you pair a device, share a trip in this way or open such a link. See [Synchronization](docs/synchronization.md).

### Web app

The web app has the interface of the desktop app. The planner is compiled to WebAssembly and runs in a web worker on your device, so the planning happens in your browser. The first visit downloads the timetable, which is about 12 MB, and the browser keeps it for later visits.

Booking sites do not accept requests from a web page, so the web app has no live prices and shows estimates only. The desktop app looks up live prices and learns from them. The web app also searches long legs one after the other where the desktop app uses several threads, so a long search takes longer.

The web app stores trips in the browser, and other browsers and devices do not see them unless you pair them or share a trip. You can also save a trip as a file in the share dialog and import it on the other device.

The web app works on phones and tablets. On a phone, the planning tab shows the list or the map, and a List and Map slider under the tabs switches between the two. When the phone is in landscape, the list and the map are side by side. On a touch screen, you can drag a place by its grip, or move it up or down with the buttons in its settings. A small plus button on the top and bottom edge of each place adds a place on that side.

## Where the data comes from

The trains and times come from public timetable feeds of railway operators and transport authorities, mostly collected by the [Transitous](https://transitous.org) project. The app downloads a timetable file from the releases of this repository. A GitHub workflow rebuilds that file every Monday and a build is valid for 90 days. The About page of the app lists every feed with its license.

Besides the timetable, the app makes five kinds of requests. It loads map tiles from [OpenFreeMap](https://openfreemap.org), it asks [Photon](https://photon.komoot.io) for more places when you search and for the name of a place that you add on the map, it asks booking sites for the live price of a ticket when you price a trip, and it asks the European Central Bank for exchange rates. After you pair a device, share a trip for editing or viewing, or open such a link, it also exchanges encrypted data with Nostr relays. The web app makes all of these requests except the requests to booking sites and to the European Central Bank. The place search itself does not need a network connection. It finds the stations in the timetable and the cities in the built-in city list, and it adds the Photon results below these when Photon can be reached. The map shows an outline of Europe and North America when it cannot load the tiles. The outline has the coast lines, the lakes, the country borders, a simplified rail network and the names of the biggest cities. The rest of the world has only the land and the lakes. The app replaces it with the tiles of OpenFreeMap as soon as the first tile has loaded. The data of the outline is described in `ui/shared/src/map-data/README.md`.

## Status

BTT is in early development. The first release is `v0.1.0`, so expect rough edges and changes to the stored format of trips. Links written by older versions keep opening in the viewer.

Timetable coverage is wide but uneven. The data covers most of Europe. In the United States and Canada it covers the intercity trains of Amtrak, VIA Rail and Brightline, and the regional trains of most commuter railways. Some regional railways are missing, such as exo in Montréal, SMART and ACE in California, and Rail Runner in New Mexico. For some regional railways, the app shows the name of the line because the data has no train numbers. The quality of prices differs per operator. Ten North American commuter railways have their published fares. The estimates for Amtrak between Boston, New York and Washington rest on a few published fares. All other North American prices are rough estimates, because the app has no measured fares for these trains. An overnight ride on an Amtrak or VIA Rail sleeper train also has an estimated price for a bed, from a few published fares. Night trains have their own price model because they cost differently from day trains.

## Development

The app is a [Tauri](https://tauri.app) program with a Rust backend and a Svelte frontend. You need Rust 1.95 or newer and Node 24. On Linux you also need the [system libraries Tauri depends on](https://tauri.app/start/prerequisites/#linux).

Install the dependencies and start the app:

```bash
npm ci
npm run dev
```

The web app needs the `wasm32-unknown-unknown` Rust target and a `wasm-bindgen` command line tool of the same version as the `wasm-bindgen` crate in `Cargo.lock`. Build the module once and start the dev server:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked
npm run wasm --workspace ui/web -- --debug
npm run dev --workspace ui/web
```

A release build (`npm run wasm --workspace ui/web`) also runs `wasm-opt` from [binaryen](https://github.com/WebAssembly/binaryen), which `npm ci` installs.

The dev server has no timetable. Run `node tools/assemble-pages-site.js site` after a build to see how the site gets its copy of the newest one.

Run the checks that CI runs:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run check
npm test
```

The builder compiles DuckDB from source, which takes about 15 minutes on a cold build. CI links the prebuilt library instead. To do the same locally, add `--no-default-features` and set `DUCKDB_DOWNLOAD_LIB=1`, for example `DUCKDB_DOWNLOAD_LIB=1 cargo test -p btt-builder --no-default-features`.

### Code structure

The Rust code is a workspace of small crates, and the frontend is an npm workspace of three packages.

* `btt-model` holds the types of trips, journeys and tickets that the other crates share.
* `btt-builder` turns timetable feeds into the timetable file, and `btt-timetable` reads that file.
* `btt-router` and `btt-planner` search the trains and choose a journey for every leg.
* `btt-fares`, `btt-quotes` and `btt-ticketing` estimate prices, read live prices and find the cheapest tickets.
* `btt-geo` and `btt-storage` handle places and the local database.
* `btt-backend` holds the backend logic that the desktop app and the web app share, such as pricing a trip and writing a share link.
* [`otw`](crates/otw/README.md), `otw-devices`, `otw-nostr` and `btt-sync` keep trips the same on several devices. See [Synchronization](docs/synchronization.md).
* `src-tauri` is the app itself, which exposes the crates to the frontend. The TypeScript types in `ui/shared/src/bindings.ts` are generated from the Rust types.
* `btt-web` is the backend as a WebAssembly module, with the same commands as `src-tauri`.
* `ui/app` is the desktop interface, `ui/viewer` is the web viewer, `ui/web` runs the desktop interface in the browser and `ui/shared` holds what they have in common.

### Documentation

* [Journey planning](docs/journey-planning.md) explains how the planner chooses a journey.
* [Price model](docs/price-model.md) explains how the app estimates ticket prices.
* [Night train fares](docs/night-train-fares.md) explains how the app prices night trains.
* [Synchronization](docs/synchronization.md) explains how devices and people share trips.
* [`otw`](crates/otw/README.md) is the library that synchronization uses to share objects. Other applications can use it too.

## License

BTT is released under the [Hippocratic License 3.0](LICENSE.md).
