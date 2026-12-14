//! Images from the server: acorn-images, fetched with the account's credentials.

use std::{path::PathBuf, sync::Arc};

pub use acorn_images::*;
use puzil_zulip::Client;

/// The image cache for an account.
pub fn images(client: Client, dir: PathBuf) -> Images {
    Images::new(
        Arc::new(move |url: String| {
            let client = client.clone();
            Box::pin(async move { client.get_bytes(&url).await.map_err(|e| e.to_string()) })
        }),
        dir,
    )
    // Gravatar's identicon (asked for with `d=identicon`, as Zulip does for organizations
    // without an icon) is flat but not quite symmetric.
    .with_default_test(Arc::new(|url, flat| url.contains("gravatar.com/") && url.contains("d=identicon") && flat > 0.85))
}
