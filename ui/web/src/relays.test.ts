import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { type RelayBackend, RelayConnections } from "./relays";

/** A connection that the test controls. */
class TestSocket {
  static readonly OPEN = 1;
  static created: TestSocket[] = [];
  readyState = 0;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;

  constructor(readonly url: string) {
    TestSocket.created.push(this);
  }

  send(message: string): void {
    this.sent.push(message);
  }

  close(): void {
    this.readyState = 3;
  }

  open(): void {
    this.readyState = TestSocket.OPEN;
    this.onopen?.();
  }
}

/** A backend that records which connections are open. */
class TestBackend implements RelayBackend {
  isNeeded = true;
  events: string[] = [];
  needs_relays = (): boolean => this.isNeeded;
  open_relay = (relay: number): void => void this.events.push(`open ${relay}`);
  close_relay = (relay: number): void => void this.events.push(`close ${relay}`);
  receive_relay_message = (_relay: number, message: string): boolean => message === "refuse";
  keepalive_message = (): string => "keepalive";
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", TestSocket);
  TestSocket.created = [];
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

test("The app does not connect before the backend needs the relays", () => {
  const backend = new TestBackend();
  backend.isNeeded = false;
  const relays = new RelayConnections(backend, ["wss://a.example"]);
  relays.update();
  relays.updateNow();
  expect(TestSocket.created).toHaveLength(0);
  backend.isNeeded = true;
  relays.update();
  relays.update();
  expect(TestSocket.created).toHaveLength(1);
});

test("The delay between failed attempts doubles until the relay sends a message", () => {
  const relays = new RelayConnections(new TestBackend(), ["wss://a.example"]);
  relays.update();
  TestSocket.created[0]?.onclose?.();
  vi.advanceTimersByTime(1000);
  expect(TestSocket.created).toHaveLength(2);
  TestSocket.created[1]?.onclose?.();
  vi.advanceTimersByTime(1000);
  expect(TestSocket.created).toHaveLength(2);
  vi.advanceTimersByTime(1000);
  expect(TestSocket.created).toHaveLength(3);
  TestSocket.created[2]?.open();
  TestSocket.created[2]?.onmessage?.({ data: "text" });
  TestSocket.created[2]?.onclose?.();
  vi.advanceTimersByTime(1000);
  expect(TestSocket.created).toHaveLength(4);
});

test("A silent connection is tested and then closed", () => {
  const backend = new TestBackend();
  new RelayConnections(backend, ["wss://a.example"]).update();
  const [socket] = TestSocket.created;
  socket?.open();
  vi.advanceTimersByTime(30_000);
  expect(socket?.sent).toEqual(["keepalive"]);
  vi.advanceTimersByTime(30_000);
  expect(backend.events).toEqual(["open 0", "close 0"]);
});

test("The connection closes when the backend refuses a message", () => {
  const backend = new TestBackend();
  new RelayConnections(backend, ["wss://a.example"]).update();
  const [socket] = TestSocket.created;
  socket?.open();
  socket?.onmessage?.({ data: "refuse" });
  expect(socket?.readyState).toBe(3);
  expect(backend.events).toEqual(["open 0", "close 0"]);
});
