// The connections to the relays. The backend decides what to send, and this file opens the
// connections and connects again after a failure.

/** The functions of the backend that this file uses. */
export interface RelayBackend {
  needs_relays(): boolean;
  open_relay(relay: number): void;
  close_relay(relay: number): void;
  /** Processes a message and returns whether the connection must close. */
  receive_relay_message(relay: number, message: string): boolean;
  keepalive_message(): string;
}

/** The time before the first attempt to connect again. Each failure doubles it. */
const SHORTEST_DELAY_MILLISECONDS = 1000;

/** The longest time between two attempts to connect. */
const LONGEST_DELAY_MILLISECONDS = 5 * 60 * 1000;

/**
 * The time until the app tests a connection that receives nothing. After the same time without an
 * answer, the app closes the connection.
 */
const KEEPALIVE_MILLISECONDS = 30 * 1000;

/** The connection to one relay. */
class RelayConnection {
  private socket: WebSocket | null = null;
  private delay = SHORTEST_DELAY_MILLISECONDS;
  private reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  private keepaliveTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly backend: RelayBackend,
    private readonly relay: number,
    private readonly url: string,
  ) {}

  /** Connects if there is no connection and no attempt is waiting. */
  connect(): void {
    if (this.socket !== null || this.reconnectTimer !== undefined) {
      return;
    }
    const socket = new WebSocket(this.url);
    this.socket = socket;
    socket.onopen = () => {
      this.backend.open_relay(this.relay);
      this.restartKeepalive(false);
    };
    socket.onmessage = (event: MessageEvent<unknown>) => {
      // A relay that only accepts connections does not reset the delay.
      this.delay = SHORTEST_DELAY_MILLISECONDS;
      this.restartKeepalive(false);
      if (
        typeof event.data === "string" &&
        this.backend.receive_relay_message(this.relay, event.data)
      ) {
        this.disconnect();
      }
    };
    socket.onclose = () => this.disconnect();
  }

  /** Connects now, also when an attempt is waiting. */
  connectNow(): void {
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = undefined;
    this.delay = SHORTEST_DELAY_MILLISECONDS;
    this.connect();
  }

  /** Sends a message, or drops it without a connection. A new connection sends all data again. */
  send(message: string): void {
    if (this.socket?.readyState === WebSocket.OPEN) {
      this.socket.send(message);
    }
  }

  /** Closes the connection and plans the next attempt. */
  private disconnect(): void {
    const socket = this.socket;
    if (socket === null) {
      return;
    }
    this.socket = null;
    clearTimeout(this.keepaliveTimer);
    socket.onopen = socket.onmessage = socket.onclose = null;
    socket.close();
    this.backend.close_relay(this.relay);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = undefined;
      if (this.backend.needs_relays()) {
        this.connect();
      }
    }, this.delay);
    this.delay = Math.min(this.delay * 2, LONGEST_DELAY_MILLISECONDS);
  }

  /** Waits for a message. The first timeout tests the connection, and the second one closes it. */
  private restartKeepalive(isTested: boolean): void {
    clearTimeout(this.keepaliveTimer);
    this.keepaliveTimer = setTimeout(() => {
      if (isTested) {
        this.disconnect();
      } else {
        this.send(this.backend.keepalive_message());
        this.restartKeepalive(true);
      }
    }, KEEPALIVE_MILLISECONDS);
  }
}

/** The connections to all relays. */
export class RelayConnections {
  private readonly connections: RelayConnection[];

  constructor(
    private readonly backend: RelayBackend,
    urls: readonly string[],
  ) {
    this.connections = urls.map((url, relay) => new RelayConnection(backend, relay, url));
  }

  /** Connects to the relays if the backend needs them. */
  update(): void {
    if (this.backend.needs_relays()) {
      for (const connection of this.connections) {
        connection.connect();
      }
    }
  }

  /** Connects without a delay, for example when the network returns. */
  updateNow(): void {
    if (this.backend.needs_relays()) {
      for (const connection of this.connections) {
        connection.connectNow();
      }
    }
  }

  /** Sends a message to one relay. */
  send(relay: number, message: string): void {
    this.connections[relay]?.send(message);
  }
}
