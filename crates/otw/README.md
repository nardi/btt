<div align="center">

  <h2 align="center">
  otw - Object sharing with single ownership and move/clone semantics
  </h2>

</div>

## Introduction

`otw` (One Train Working) is a Rust library that synchronizes objects between several devices and lets several people edit them. It works through stores that do not have to be trusted, such as public servers. The name refers to the railway rule that only the train that has the token can enter a section of single track.

1. Each copy of an object has one owner, which is the device that saved it last. An edit moves the ownership to the device that edits.
2. It discards no edit. If two devices edit a copy before they receive the edit of each other, the object has two copies, and each copy has its own owner.
3. It encrypts and signs each blob that leaves a device. A store cannot read or change an object.
4. It has no network, disk, clock or random source. Your application supplies them, so a test can run any order of operations.

### Why?

Distributed applications, like file synchronization or collaborative document editing, are hard to get right. As a result, existing solutions are often quite complex, and require some not insignificant amount of infrastructure to be set up. The idea of `otw` is to take a very simple concurrency model that allows for a simple implementation, and make it usable for apps with a limited set of needs.

Applications such as BigTrainTrip (for which `otw` was developed) produce a list of relatively simple objects, and the main need for networking is for users to share these objects among their own devices and with others. The single-ownership model with a copy on conflict gives some simple rules to follow, can never result in an invalid object state, and is in many cases sufficient.

As an example, git uses a similar model. Each device has its own copy of the repo, and can add commits on top of a branch `b1`, and use push/pull to send these to the other devices. However, if device `A` has modified `b1` locally and device `B` tries to push some changes on `b1` to `A`, that will fail. In git, there are two options you have: (1) `B` creates a new branch `b2` and both versions live next to each other, and (2) `B` replays their changes on top of `A`'s version of `b1`, or merges the two versions.

`otw` has no reconciliation/merge functionality and so always creates the copy. Rather than a technical restriction, "One Train Working" is more of a metaphor that should be sensible for the application workflow. For example, you are generally not editing your own files on multiple devices at the same time, so in this case the "handover" from device to device should usually happen without conflict. However, for applications which for example require real-time collaborative editing between multiple users, this is likely not the thing to use.

## Using the library

The library is not on crates.io, so add it as a Git dependency:

```toml
[dependencies]
otw = { git = "https://github.com/nardi/btt" }
```

### Terms

- **Object.** A value that the application shares, for example one trip. The value is a list of bytes, and `otw` does not read them. An `ObjectId` of 16 bytes identifies the object on all devices.
- **Copy.** One value of an object on a device. A new object has one copy, and concurrent edits create more. A `CopyId` identifies a copy on one device only, so another device has a different `CopyId` for the same copy.
- **Version.** A saved state of a copy, which contains a value or records a deletion. Each edit creates a new version. A **head** is a version that no other version on the device is based on.
- **Blob.** An encrypted and signed version. Devices exchange versions only as blobs.
- **Space.** A set of objects that have the same encryption and signature keys. A `SpaceId` identifies the space. Access applies to a whole space, so objects for different people belong in different spaces.
- **Store.** A place that contains blobs, so that two devices do not have to be online at the same time. A Nostr relay and `MemoryStore` are examples. A store does not receive the `SpaceSecret` or the `ReadKey`.
- **Slot.** A place in a store for one blob. Only one run of an application creates versions for a slot.
- **Transport.** The code that connects the library to one store. It performs each `TransportCommand` on the store and reports each `TransportEvent`.
- **Client.** A `Client` contains the open spaces of one device and its connections to stores. It does not access a disk or a network.

### Keys

A `SpaceSecret` is 32 random bytes that the application creates for a new space. `otw` derives the `SpaceId`, a signing key and a `ReadKey` from it. A `ReadKey` decrypts the blobs of the space, but it cannot sign a blob.

A `SpaceAccess` contains the keys that a device has for a space. It is either `Editor`, with the `SpaceSecret`, or `Viewer`, with the `SpaceId` and the `ReadKey`. A device has these keys when the application passes the `SpaceAccess` to `Client::add_space`. An editor can create, edit and delete objects. A viewer can only read them, because other devices ignore a blob without a valid signature.

`otw` does not send keys. The application sends them to another device or person, for example in a link. `SpaceAccess::to_viewer` creates the access for a viewer.

### Example

In this example, two devices edit one object at the same time. It uses `MemoryStore`, which is a store in memory for tests, and the `rand` crate.

```rust
use otw::{
    Client, ClientError, ConnectionId, Content, CopyId, Environment, ObjectId, SpaceAccess,
    SpaceSecret, StorageChange, memory_store::MemoryStore,
};

/// Saves a change and then permits the client to publish it.
fn save(client: &mut Client, change: &StorageChange) {
    // An application writes `change` to its database here.
    client.confirm_storage(change);
}

/// Connects to the store and exchanges messages until the client has no more commands.
fn synchronize(client: &mut Client, store: &mut MemoryStore, environment: &mut Environment) {
    client.add_connection(ConnectionId(0));
    loop {
        let commands = client.list_commands();
        if commands.is_empty() {
            break;
        }
        for (connection, command) in commands {
            for event in store.perform_command(command) {
                let change = client.receive_event(connection, &event, environment);
                if let Some(change) = change.expect("The store contains a damaged blob.") {
                    save(client, &change);
                }
            }
        }
    }
}

fn main() -> Result<(), ClientError> {
    let mut fill_random_bytes = |bytes: &mut [u8]| rand::fill(bytes);
    let mut environment = Environment {
        // An application passes the current Unix time.
        now: 1_800_000_000,
        fill_random_bytes: &mut fill_random_bytes,
    };

    let access = SpaceAccess::Editor(SpaceSecret::from_bytes(environment.create_random_bytes()));
    let space = access.derive_space_id();
    let object = ObjectId(environment.create_random_bytes());
    let copy = CopyId(environment.create_random_bytes());
    let mut store = MemoryStore::default();
    let (mut alice, mut bob) = (Client::default(), Client::default());
    alice.add_space(access.clone(), Vec::new());
    bob.add_space(access, Vec::new());

    let change = alice.create_object(space, object, copy, b"Vienna".to_vec(), &mut environment)?;
    save(&mut alice, &change);
    synchronize(&mut alice, &mut store, &mut environment);
    synchronize(&mut bob, &mut store, &mut environment);

    // A `CopyId` is local to a device, so Bob looks up the copy that he received.
    let mut received_copies = bob.list_copies(space).map(|(received_copy, _)| received_copy);
    let bob_copy = received_copies.next().expect("Bob received the object.");
    drop(received_copies);

    // Each device edits the copy before it receives the edit of the other one.
    let value = Content::Value(b"Rome".to_vec());
    let change = alice.edit_copy(space, copy, value, &mut environment)?;
    save(&mut alice, &change);
    let value = Content::Value(b"Oslo".to_vec());
    let change = bob.edit_copy(space, bob_copy, value, &mut environment)?;
    save(&mut bob, &change);

    synchronize(&mut alice, &mut store, &mut environment);
    synchronize(&mut bob, &mut store, &mut environment);
    synchronize(&mut alice, &mut store, &mut environment);

    // The object has two copies, one for each edit.
    assert_eq!(alice.list_copies(space).count(), 2);
    assert_eq!(bob.list_copies(space).count(), 2);
    Ok(())
}
```

An application with a real store does these steps:

1. Save each `StorageChange`, which contains a new head and the slots of the heads to delete. Then call `Client::confirm_storage`. The client does not publish a change before that.
2. Call `Client::list_commands` after each change, and let a transport perform the commands.
3. Pass each `TransportEvent` from the transport to `Client::receive_event`.
4. After a restart, open each space with `Client::add_space`, with the saved `SpaceAccess` and heads.

## Limits

- The blob of an object can be 64 KiB at most. Each run of the application that edits an object makes its blob about 15 bytes longer, and `otw` does not remove these bytes.
- Anyone who has the `SpaceSecret` can edit and delete all objects in the space. You cannot take it back. To remove an editor, copy the objects to a new space with `Client::copy_heads`.
- A store sees the size and time of each blob, and which blobs are in the same space.
- A store can lose blobs. A device that has an object sends it again when it connects, so an object is lost only when no store and no device has it.

## Related crates

- [`otw-devices`](../otw-devices) pairs and unpairs the devices of one person.
- [`otw-nostr`](../otw-nostr) is a transport that uses [Nostr](https://github.com/nostr-protocol/nostr) relays as stores.

[BigTrainTrip](../../README.md) uses all three. Its [synchronization document](../../docs/synchronization.md) describes the result.

## Status

`otw` is in early development, so its interface and its blob format can change. To run its tests:

```bash
cargo test -p otw
```

## License

`otw` is released under the [Hippocratic License 3.0](../../LICENSE.md).
