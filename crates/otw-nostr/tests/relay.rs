//! A test with a relay program.
//!
//! The test needs a relay that accepts the event kind of `otw-nostr`. The environment variable
//! `OTW_TEST_RELAY` contains its address, for example `ws://127.0.0.1:6969`.

use std::{
    net::TcpStream,
    time::{Duration, Instant},
};

use otw::{
    Client, ConnectionId, Content, CopyId, Environment, ObjectId, SpaceAccess, SpaceId, SpaceSecret,
};
use otw_nostr::RelayConnection;
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

const CONNECTION: ConnectionId = ConnectionId(0);
const TIME_LIMIT: Duration = Duration::from_secs(10);

fn fill_random_bytes(bytes: &mut [u8]) {
    getrandom::fill(bytes).unwrap();
}

/// Calls a function with the current time and a random source.
fn run_with_environment<Output>(operation: impl FnOnce(&mut Environment) -> Output) -> Output {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    operation(&mut Environment {
        now,
        fill_random_bytes: &mut fill_random_bytes,
    })
}

/// A device that is connected to the relay.
struct Device {
    client: Client,
    connection: RelayConnection,
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    space: SpaceId,
}

impl Device {
    fn connect(relay: &str, secret: &SpaceSecret) -> Self {
        let mut client = Client::default();
        client.add_space(SpaceAccess::Editor(secret.clone()), Vec::new());
        client.add_connection(CONNECTION);
        let mut connection = RelayConnection::default();
        connection.add_signing_key(secret.derive_signing_key());
        let (socket, _) = tungstenite::connect(relay).unwrap();
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            let time_limit = Duration::from_millis(100);
            stream.set_read_timeout(Some(time_limit)).unwrap();
        }
        Self {
            client,
            connection,
            socket,
            space: secret.derive_space_id(),
        }
    }

    /// Synchronizes until the condition is true.
    fn synchronize_until(&mut self, condition: impl Fn(&Client) -> bool) {
        let start = Instant::now();
        while !condition(&self.client) {
            assert!(start.elapsed() < TIME_LIMIT, "The relay did not answer.");
            for (_, command) in self.client.list_commands() {
                for message in self.connection.send_command(command).messages {
                    self.socket.send(Message::text(message)).unwrap();
                }
            }
            let Ok(Message::Text(message)) = self.socket.read() else {
                continue;
            };
            let output = self.connection.receive_message(&message);
            for message in output.messages {
                self.socket.send(Message::text(message)).unwrap();
            }
            for event in output.events {
                let change = run_with_environment(|environment| {
                    self.client.receive_event(CONNECTION, &event, environment)
                });
                if let Some(change) = change.unwrap() {
                    self.client.confirm_storage(&change);
                }
            }
        }
    }

    fn list_values(&self) -> Vec<Content> {
        self.client
            .list_copies(self.space)
            .map(|(_, version)| version.content.clone())
            .collect()
    }
}

#[test]
#[ignore = "The test needs a relay program."]
fn two_devices_share_an_object_through_a_relay() {
    let relay = std::env::var("OTW_TEST_RELAY").expect("OTW_TEST_RELAY contains no address.");
    let mut secret = [0; 32];
    fill_random_bytes(&mut secret);
    let secret = SpaceSecret::from_bytes(secret);

    let mut first = Device::connect(&relay, &secret);
    let mut second = Device::connect(&relay, &secret);
    let (space, copy) = (first.space, CopyId([1; 16]));
    let change = run_with_environment(|environment| {
        first
            .client
            .create_object(space, ObjectId([1; 16]), copy, vec![1], environment)
    });
    first.client.confirm_storage(&change.unwrap());
    first.synchronize_until(Client::is_uploaded);
    second.synchronize_until(|client| client.list_copies(space).count() == 1);

    // The second device replaces the object, and the first device receives the change through its
    // open subscription.
    let copy = second.client.list_copies(space).next().unwrap().0;
    let change = run_with_environment(|environment| {
        second
            .client
            .edit_copy(space, copy, Content::Value(vec![2]), environment)
    });
    second.client.confirm_storage(&change.unwrap());
    second.synchronize_until(Client::is_uploaded);
    first.synchronize_until(|client| {
        client
            .list_copies(space)
            .any(|(_, version)| version.content == Content::Value(vec![2]))
    });
    assert_eq!(first.list_values(), [Content::Value(vec![2])]);

    // A new device finds only the last version.
    let mut third = Device::connect(&relay, &secret);
    third.synchronize_until(Client::is_uploaded);
    assert_eq!(third.list_values(), [Content::Value(vec![2])]);
}
