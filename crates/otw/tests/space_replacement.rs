//! Tests in which several devices replace the keys of a space with [`Client::copy_heads`].

use otw::{
    Client, ConnectionId, Content, CopyId, Environment, ObjectId, SpaceAccess, SpaceId,
    SpaceSecret, TransportCommand, TransportEvent,
};

const STORE: ConnectionId = ConnectionId(0);

fn create_access(byte: u8) -> SpaceAccess {
    SpaceAccess::Editor(SpaceSecret::from_bytes([byte; 32]))
}

/// A device that opens a space, and later opens another space in its place.
struct Device {
    client: Client,
    old_space: SpaceId,
    new_space: SpaceId,
    /// The byte for the random source. It changes after each use, so that all IDs differ.
    random_byte: u8,
}

impl Device {
    fn new(random_byte: u8) -> Self {
        let mut client = Client::default();
        client.add_connection(STORE);
        client.add_space(create_access(1), Vec::new());
        Self {
            client,
            old_space: create_access(1).derive_space_id(),
            new_space: create_access(2).derive_space_id(),
            random_byte,
        }
    }

    /// Creates an object, or edits the only copy of an object that the space already contains.
    fn write(&mut self, space: SpaceId, object: ObjectId, content: Option<&str>) {
        let random_byte = &mut self.random_byte;
        let mut environment = Environment {
            now: 10,
            fill_random_bytes: &mut |bytes| {
                bytes.fill(*random_byte);
                *random_byte += 1;
            },
        };
        let content = content.map_or(Content::Deletion, |text| {
            Content::Value(text.as_bytes().to_vec())
        });
        let copy = self
            .client
            .list_copies(space)
            .find(|(_, version)| version.object == object)
            .map(|(copy, _)| copy);
        let change = match (copy, content) {
            (Some(copy), content) => self
                .client
                .edit_copy(space, copy, content, &mut environment),
            (None, Content::Value(value)) => {
                self.client
                    .create_object(space, object, CopyId(object.0), value, &mut environment)
            }
            (None, Content::Deletion) => panic!("The object does not exist."),
        };
        self.client.confirm_storage(&change.unwrap());
    }

    /// Copies the heads to the new space. Returns the number of heads that were missing there.
    fn replace_space(&mut self) -> usize {
        self.client.add_space(create_access(2), Vec::new());
        let changes = self
            .client
            .copy_heads(self.old_space, self.new_space, |_| true)
            .unwrap();
        for change in &changes {
            self.client.confirm_storage(change);
        }
        changes.len()
    }

    fn receive(&mut self, event: &TransportEvent) {
        let random_byte = &mut self.random_byte;
        let mut environment = Environment {
            now: 10,
            fill_random_bytes: &mut |bytes| {
                bytes.fill(*random_byte);
                *random_byte += 1;
            },
        };
        let change = self
            .client
            .receive_event(STORE, event, &mut environment)
            .unwrap();
        if let Some(change) = change {
            self.client.confirm_storage(&change);
        }
    }

    fn list_texts(&self, space: SpaceId) -> Vec<String> {
        let mut texts: Vec<_> = self
            .client
            .list_copies(space)
            .map(|(_, version)| match &version.content {
                Content::Value(value) => String::from_utf8(value.clone()).unwrap(),
                Content::Deletion => panic!("A copy cannot be a deletion."),
            })
            .collect();
        texts.sort();
        texts
    }
}

/// Performs the commands of each device, and sends its uploads to the other device.
fn synchronize(devices: &mut [Device; 2]) {
    for _ in 0..4 {
        for sender in 0..2 {
            for (_, command) in devices[sender].client.list_commands() {
                match command {
                    TransportCommand::Subscribe { spaces } => {
                        for space in spaces {
                            devices[sender].receive(&TransportEvent::CaughtUp { space });
                        }
                    }
                    TransportCommand::Publish { space, blob, .. } => {
                        devices[1 - sender].receive(&TransportEvent::Received { space, blob });
                    }
                    TransportCommand::Remove { .. } => {}
                }
            }
        }
    }
}

const ROME: ObjectId = ObjectId([1; 16]);
const OSLO: ObjectId = ObjectId([2; 16]);

fn create_synchronized_devices() -> [Device; 2] {
    let mut devices = [Device::new(10), Device::new(100)];
    let space = devices[0].old_space;
    devices[0].write(space, ROME, Some("Rome"));
    devices[0].write(space, OSLO, Some("Oslo"));
    synchronize(&mut devices);
    assert_eq!(devices[1].list_texts(space), ["Oslo", "Rome"]);
    devices
}

#[test]
fn two_devices_that_copy_the_same_heads_have_one_copy() {
    let mut devices = create_synchronized_devices();
    let Device {
        old_space,
        new_space,
        ..
    } = devices[0];
    devices[0].write(old_space, OSLO, None);
    synchronize(&mut devices);
    // The deletion is also copied, so an older version cannot come back.
    for device in &mut devices {
        assert_eq!(device.replace_space(), 2);
        assert_eq!(device.replace_space(), 0);
    }
    synchronize(&mut devices);
    devices[1].write(new_space, ROME, Some("Naples"));
    synchronize(&mut devices);
    for device in &mut devices {
        assert_eq!(device.list_texts(new_space), ["Naples"]);
        // The old version has no effect after an edit in the new space.
        assert_eq!(device.replace_space(), 0);
        assert_eq!(device.list_texts(new_space), ["Naples"]);
    }
}

#[test]
fn an_edit_in_the_old_space_is_not_lost() {
    let mut devices = create_synchronized_devices();
    let Device {
        old_space,
        new_space,
        ..
    } = devices[0];
    devices[0].replace_space();
    devices[0].write(new_space, ROME, Some("Rome by Alice"));
    // The second device is offline and does not know the new space yet.
    devices[1].write(old_space, ROME, Some("Rome by Bob"));
    devices[1].write(old_space, OSLO, Some("Bergen"));
    devices[1].replace_space();
    synchronize(&mut devices);
    for device in &devices {
        assert_eq!(
            device.list_texts(new_space),
            ["Bergen", "Rome by Alice", "Rome by Bob"]
        );
    }
}
