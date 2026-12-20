use super::*;
use tokio::io::AsyncWriteExt;
#[tokio::test]
async fn local_requests() {
    for (plex, refresh, route) in [
        (false, false, "GET /Items?"),
        (true, false, "GET /library/sections/12/all?"),
        (false, true, "POST /Library/Refresh "),
        (true, true, "GET /library/sections/12/refresh "),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0; 4096];
            let mut size = 0;
            while !buffer[..size].windows(4).any(|s| s == b"\r\n\r\n") {
                let n = socket.read(&mut buffer[size..]).await.unwrap();
                assert!(n > 0);
                size += n;
            }
            let request = std::str::from_utf8(&buffer[..size]).unwrap();
            assert!(request.starts_with(route));
            assert!(request.to_lowercase().contains(if plex {
                "x-plex-token: example"
            } else {
                "x-emby-token: example"
            }));
            let data = if refresh {
                ""
            } else if plex {
                r#"{"MediaContainer":{"Metadata":[{"title":"Test","Media":[{"Part":[{"file":"ep.mkv"}]}]}]}}"#
            } else {
                r#"{"Items":[{"Name":"Test","Path":"ep.mkv"}]}"#
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                data.len(),
                data
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let result = local_catalog(plex, port, 12, "example".into(), refresh)
            .await
            .unwrap();
        server.await.unwrap();
        if refresh {
            assert!(result.is_empty())
        } else {
            assert_eq!(result[0].0, "ep.mkv")
        }
    }
}
