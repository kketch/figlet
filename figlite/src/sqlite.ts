// SPDX-License-Identifier: MIT
// A journal in SQLite, with the driver built into Node 22.5 and later.
import type { DatabaseSync } from 'node:sqlite';
import { toJson } from './json.ts';
import type { Journal } from './plan.ts';

/** Keeps the steps of one run. Use another `run` to start the same plan from the beginning. */
export function sqliteJournal(database: DatabaseSync, run: string): Journal {
  database.exec(`CREATE TABLE IF NOT EXISTS figlet_steps (
    run TEXT NOT NULL,
    step TEXT NOT NULL,
    call TEXT NOT NULL,
    result TEXT NOT NULL,
    PRIMARY KEY (run, step)
  ) WITHOUT ROWID`);
  const select = database.prepare('SELECT call, result FROM figlet_steps WHERE run = ? AND step = ?');
  const insert = database.prepare('INSERT INTO figlet_steps (run, step, call, result) VALUES (?, ?, ?, ?)');
  return {
    get(step) {
      const row = select.get(run, step);
      const call = row?.['call'], result = row?.['result'];
      return typeof call === 'string' && typeof result === 'string' ? { call, result: toJson(JSON.parse(result)) } : undefined;
    },
    set(step, { call, result }) { insert.run(run, step, call, JSON.stringify(result)); },
  };
}
