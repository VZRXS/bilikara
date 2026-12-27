// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const declared = "BILIKARA_SOURCE_COMMIT";
const checkedOut = "BILIKARA_BUILD_CHECKOUT_COMMIT";

export function resolveSourceCommit(env) {
  const origin = env[declared] === undefined ? "checkout" : "declared";
  const key = origin === "declared" ? declared : checkedOut;
  const commit = env[key] === undefined ? execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: fileURLToPath(new URL("../", import.meta.url)), encoding: "utf8", timeout: 10000,
  }).trim() : env[key];
  if (typeof commit !== "string" || commit.length !== 40 || !/^[0-9a-f]+$/.test(commit)) {
    throw new Error(`${env[key] === undefined ? "Git checkout SHA" : key} must be a 40-character lowercase hex SHA`);
  }
  return { commit, origin };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { commit, origin } = resolveSourceCommit({ [declared]: process.env[declared] });
  // Keep the two inputs distinct so Cargo and downstream steps retain the origin.
  const key = origin === "declared" ? declared : checkedOut;
  appendFileSync(process.env.GITHUB_ENV, `${key}=${commit}\n`, "utf8");
}
