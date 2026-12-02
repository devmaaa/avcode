//! Polls the opening write concurrently with stdout and preserves its error.

pub(crate) async fn with_writer<T, E>(
    write: impl Future<Output = Result<(), E>>,
    output: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    tokio::pin!(write, output);
    tokio::select! {
        biased;
        written = &mut write => {
            written?;
            output.await
        }
        result = &mut output => {
            write.await?;
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    use super::*;

    #[tokio::test]
    async fn a_blocking_peer_completes_a_four_mib_opening_write() {
        // Two independent pipe-sized buffers and a peer that takes them in
        // sequence, just as a blocking stdio reader and writer would.
        let (mut input, mut peer_in) = duplex(4096);
        let (mut peer_out, output) = duplex(4096);
        let prompt = vec![b'x'; 4 * 1024 * 1024];
        let stdout = vec![b'y'; 128 * 1024];
        let peer = async {
            let mut prefix = [0; 4096];
            peer_in.read_exact(&mut prefix).await.unwrap();
            assert_eq!(prefix, [b'x'; 4096]);
            peer_out.write_all(&stdout).await.unwrap();
            let mut rest = vec![0; prompt.len() - prefix.len()];
            peer_in.read_exact(&mut rest).await.unwrap();
            assert_eq!(rest, prompt[prefix.len()..]);
        };
        let reader = async {
            let mut reply = Vec::new();
            output
                .take(u64::try_from(stdout.len()).unwrap())
                .read_to_end(&mut reply)
                .await?;
            assert_eq!(reply, stdout);
            Ok(())
        };
        let exchange = with_writer(input.write_all(&prompt), reader);
        let (result, ()) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(exchange, peer)
        })
        .await
        .unwrap();
        result.unwrap();
    }
}
