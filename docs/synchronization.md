# Synchronization

BTT can show the same trips on several devices, and two people can edit one trip. The devices exchange encrypted data through [Nostr](https://github.com/nostr-protocol/nostr) relays, which are public servers that store and forward messages. BTT has no server or account of its own for this.

The published builds do not show the dialogs for synchronization yet. See [Builds with synchronization](#builds-with-synchronization).

## User actions

| Action | Steps | Result |
| --- | --- | --- |
| Pair a device | Scan or enter one code | Both devices show all trips and travellers of each other |
| Install on an iPhone or iPad | Select "Connect", then add BTT to the Home Screen | The browser and the installed app show the same trips |
| Name a device | Enter a name in the dialog with the paired devices | The other devices show the name |
| Unpair a device | Select "Unpair" next to the device | The device keeps a copy of its trips and receives no later changes |
| Share for editing | Send a link | The receiver sees and can edit the trip |
| Share for viewing | Send a link | The receiver sees each change and can save a private copy |
| Leave a trip | Remove the trip from the list | The other people keep the trip |
| Stop sharing | Select this in the share dialog | The other people lose the trip, and the devices of the user keep it |
| Delete for everyone | Select this in the share dialog | All people lose the trip |

Only the person who created the trip sees "Stop sharing" and "Delete for everyone".

A code connects all devices that are paired with either of the two devices. For example, if you pair A with B, C with D, and then B with C, all four devices show the same trips. The other devices stay connected when you unpair one of them.

A connection has no end date. BTT connects to a relay only after the user pairs a device, connects an installed app, or shares or opens a trip through a link. It synchronizes only while it is open.

## Simultaneous edits

Each trip has one owner at a time, which is the device that saved it last. An edit moves the ownership to the device that edits. If two devices edit a trip before they receive the edit of each other, the trip list shows both versions. BTT does not ask the user to select one. The user can delete the version that is not needed.

The trip list shows who created each connected trip, who edited it last and when. An open trip shows the last edit too. The paired devices of a person have the same user name and user ID. If two people with the same name created a trip and edited it last, BTT adds a short code to each name, for example "Alex (3f2a)". BTT does not show who has a trip open. An edit from another device clears the undo history, because an undo would revert that edit.

## Warning symbol

BTT shows a warning symbol on a trip that can differ between devices. The symbol is in the trip list and on the open trip.

- No relay confirmed the latest version of the trip for 30 seconds. This happens, for example, without an internet connection or when each relay refuses the upload. For a trip that you can only view, it means that BTT could not download the trip from a relay.
- The device is paired, but this trip is not synchronized. A trip that is too large for a relay is an example.

The symbol also appears on trips that wait longer than 30 seconds for the rate limit of BTT, for example after the first pairing with many trips. One relay is enough to remove the symbol, so it does not show whether another device received the trip. BTT shows no symbol for a removed trip or for a traveller that no relay confirmed.

## Upload delays

Public relays accept only a limited number of messages, so BTT delays and limits its uploads. Downloads have no delay.

- An upload of a trip or a traveller waits until it did not change for 3 seconds. Continuous changes delay it for 15 seconds at most.
- Records for pairing and unpairing have no delay, and they go before other uploads. The other queued uploads then have no delay either.
- When BTT becomes hidden, the queued uploads have no delay.
- Each relay receives 20 uploads at once at most, and then one upload per second. The first upload of many trips can therefore take several minutes.
- A relay can refuse an upload for its rate, with a reason that starts with `rate-limit`. BTT then pauses the uploads to this relay for one minute, halves the rate and sends the upload again. Each further refusal doubles the pause, up to 10 minutes. The rate increases again while the relay stores the uploads.

If a relay refuses a deletion request for its rate, BTT sends the request again only after the next connection. BTT can close before it sends a queued upload. It then sends the upload after its next start.

The delay makes it more likely that two devices edit a trip before they receive the edit of each other.

### Relay limits

The table shows what each default relay accepted from one address in December 2026. The address was in a data center, so the limits for a home connection can differ. Each event was about 1 KiB. The program sent one event at a time, for 3 minutes at most and 400 events at most. After a refusal it waited 10 seconds.

| Relay | Accepted events | First refusal |
| --- | --- | --- |
| `relay.damus.io` | 8 in the first minute, then 3 in each minute | After 6 events |
| `nos.lol` | 322 in 3 minutes | None |
| `relay.primal.net` | 400 in 138 seconds | None |

`nos.lol` and `relay.primal.net` accept more than the 60 uploads per minute of BTT. `relay.damus.io` accepts less, so it can refuse uploads from BTT. BTT then pauses and lowers the rate for this relay. The other relays receive the uploads without this delay.

## Unpaired devices

You can unpair a device from each of the other devices. The unpaired device can be offline or lost. The remaining devices change the keys of all private data, so the unpaired device cannot read or change it, even with a modified app. Each remaining device receives the new keys when it is next online.

The pairing codes from before the change no longer work. If the unpaired device is online, it changes its trips to local copies and has a new user ID. To connect the device again, pair it with a new code.

- The unpaired device can still read everything that it received earlier.
- Trips that you share with other people keep their links, so a modified app on the unpaired device can still open them. To prevent this, stop sharing the trip and send new links.
- Do not use a pairing code from before the change. The device that opens it does not connect to the others, and a modified app on the unpaired device can read its data until you pair it with a new code.
- If you pair a new device and at the same time unpair another device, the new device can stay disconnected. Its trips stay on the device. Pair it again with a new code.

## Privacy and limits

- A pairing code gives access to all trips and travellers. An edit link gives access to one trip, and the receiver can share that trip with others. Anyone who has the code or link can use it.
- A relay cannot read the trips and travellers. It can see the network address of the device, the time and size of each message, and which messages belong to the same trip.
- If you reset the app data of a device, the other devices still show its name until you unpair it.
- The paired devices receive the name of each device. A person who can open a shared trip receives the names and user IDs of the people who created it and edited it last, but not the names of their devices.
- A user ID is a random number that each trip contains. A person who can open two shared trips can see that the same user created or edited both.
- A user ID is not proof of identity. An editor with a modified app can enter the name and ID of another person.
- You cannot remove one person from a shared trip. Stop sharing the trip and send a new link to the other people.
- A person who received a trip can keep a copy after you delete it or stop sharing.
- An editor with a modified app can delete the trip for everyone.
- Public relays do not guarantee that they keep data. Each device keeps all of its trips and sends missing data to the relays when it connects. A new device needs a relay that has the data, or another device that is online.
- BTT cannot recover trips when all devices that contain them are lost.

## Pairing on an iPhone or iPad

An app on the Home Screen has other storage than the browser. When the user adds a website to the Home Screen, iOS copies the cookies of the website and no other data. BTT therefore writes the pairing code to a cookie in the browser, and the installed app reads the cookie at its first start.

The cookie has the path `/app/pairing/`, so the browser does not send it with other requests. The installed app opens this path in a hidden frame, and the service worker `pairing-worker.js` answers the request on the device. If iOS does not copy the cookie, the user can copy the pairing code from the browser and enter it in the installed app.

## Crates

- `otw` (One Train Working) contains the ownership rules and the encryption. It does not depend on BTT or on Nostr, so that another application or transport can use it.
- `otw-devices` contains the pairing and unpairing of devices for any type of record. It depends on `otw` and not on BTT or Nostr.
- `otw-nostr` contains the transport, which converts the commands of `otw` to Nostr messages and has the upload queue.
- `btt-sync` connects these crates to the trips and travellers. `src-tauri` and `btt-web` save its changes and open the connections.

## Test builds

CI uploads builds with synchronization for each pull request. Download them under "Artifacts" on the summary page of the CI run. You must sign in to GitHub. GitHub deletes the files after 14 days.

| Artifact | Content |
| --- | --- |
| `desktop-Linux`, `desktop-Windows`, `desktop-macOS` | An archive with the desktop app, which needs no installer |
| `web-app` | The web app with its WebAssembly backend, the viewer and a timetable |

The desktop apps are not signed, so Windows and macOS ask you to confirm that you want to open them. A test app has its own data folder, so the data of an installed app does not change. To test with your own trips, save them as files in the installed app and import the files.

To run the web app, extract `web-app` into a folder and serve that folder:

```bash
python3 -m http.server 8080 --bind 127.0.0.1 -d <folder>
```

Then open `http://127.0.0.1:8080/app/`. A phone needs an HTTPS address, for example from `tailscale serve 8080`.

A share link contains the address of the published web app, where synchronization is off. With a test build, select "Pair a device" and paste the link into the dialog.

## Builds with synchronization

Set `VITE_SYNCHRONIZATION=true` for the build or the dev server. This applies to the desktop app and to the web app:

```bash
BTT_DATA_DIRECTORY=/tmp/btt-test VITE_SYNCHRONIZATION=true npm run dev
VITE_SYNCHRONIZATION=true npm run dev --workspace ui/web
```

A desktop app from this code changes the format of the database, and a released app cannot open a database with a newer format. Set `BTT_DATA_DIRECTORY`, or add `--config src-tauri/test-build.conf.json` to `tauri build`, to keep the data of an installed app.

`BTT_RELAY_URLS` replaces the relay list when the desktop app starts. `VITE_RELAY_URLS` replaces it when the web app is built. Both contain addresses with commas between them.

The tests with a relay use the Python program [`nostr-relay`](https://pypi.org/project/nostr-relay/). Version 1.14 does not install on Python 3.14, but Python 3.13 works. Start it and run the tests of the transport:

```bash
pip install nostr-relay
nostr-relay -c crates/otw-nostr/tests/relay.yaml serve
OTW_TEST_RELAY=ws://127.0.0.1:6969 cargo test -p otw-nostr --test relay -- --ignored
```

The program `measure_upload_rate` reports how many events a relay accepts from one address. It writes events to the relay, asks the relay to delete them and reports how many the relay still returns:

```bash
cargo run -p otw-nostr --example measure_upload_rate -- <relay address>
```

Then test two browsers. This test needs Chrome, or the path of another Chromium browser in `BROWSER_PATH`:

```bash
cargo run -p btt-timetable --example small_bundle -- target/test.bundle
npm run wasm --workspace ui/web -- --debug
VITE_SYNCHRONIZATION=true VITE_RELAY_URLS=ws://127.0.0.1:6969 npm run build --workspace ui/web
BUNDLE_PATH=$PWD/target/test.bundle npm run test:browser --workspace ui/web
```
