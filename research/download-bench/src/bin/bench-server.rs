// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use download_bench::{
    Result,
    server::{Config, Server},
};
use std::io::Write;
use tokio::io::AsyncBufReadExt;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let config: Config =
        serde_json::from_str(&std::env::args().nth(1).unwrap_or_else(|| "{}".into()))?;
    let server = Server::bind(config).await?;
    println!("{}", serde_json::to_string(&server.ready)?);
    std::io::stdout().flush()?;
    let report = server
        .run(async {
            let _ = tokio::io::BufReader::new(tokio::io::stdin())
                .lines()
                .next_line()
                .await;
        })
        .await?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
