import { expect, test } from "vitest";

import { StateWriter } from "./state-writer";

/** Returns a storage that saves states, and that fails for the first `failureCount` writes. */
function createStorage(failureCount = 0) {
  const saved: string[] = [];
  let remainingFailures = failureCount;
  const write = async (json: string): Promise<void> => {
    await Promise.resolve();
    if (remainingFailures > 0) {
      remainingFailures -= 1;
      throw new Error("The storage is full.");
    }
    saved.push(json);
  };
  return { saved, write };
}

test("Only the newest of the waiting states is saved and confirmed", async () => {
  const { saved, write } = createStorage();
  const confirmed: number[] = [];
  const writer = new StateWriter(write, (changeCount) => confirmed.push(changeCount));
  writer.save("a", 1);
  writer.save("b", 2);
  writer.save("c", 3);
  await writer.finish();
  expect(saved).toEqual(["a", "c"]);
  expect(confirmed).toEqual([1, 3]);
});

test("A state is confirmed only after a successful write", async () => {
  const { saved, write } = createStorage(1);
  const confirmed: number[] = [];
  const isConfirmed = new Promise<void>((resolve) => {
    const writer = new StateWriter(
      write,
      (changeCount) => {
        confirmed.push(changeCount);
        resolve();
      },
      0,
    );
    writer.save("a", 1);
  });
  await isConfirmed;
  expect(saved).toEqual(["a"]);
  expect(confirmed).toEqual([1]);
});

test("A stopped writer drops the waiting state", async () => {
  const { saved, write } = createStorage();
  const writer = new StateWriter(write, () => {});
  writer.save("a", 1);
  writer.save("b", 2);
  writer.stop();
  await writer.finish();
  writer.save("c", 3);
  expect(saved).toEqual(["a"]);
});
