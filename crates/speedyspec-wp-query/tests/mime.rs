//! `wp_post_mime_type_where()` and `wp_match_mime_types()` (post.php, 7.2-RC2 L3900-L4001) against stock's answers.
//!
//! Each case's input and expected answer are `serialize()`d from stock WordPress's own functions run on the static
//! PHP (the case tables below were printed by that run), so the order `asort()` leaves in `wp_match_mime_types()`'s
//! answer is PHP's own.

use speedyspec_php_serialize::{PhpValue, unserialize};
use speedyspec_wp_query::{match_mime_types, post_mime_type_where};

fn value(serialized: &[u8]) -> PhpValue {
    unserialize(serialized).expect("a case PHP serialized")
}

const WHERE: &[(&[u8], &[u8], &[u8])] = &[
    (
        br#"s:5:"image";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:5:"image";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:10:"image/jpeg";"#,
        br#""#,
        br#" AND (post_mime_type = 'image/jpeg') "#,
    ),
    (
        br#"s:10:"image/jpeg";"#,
        br#"p"#,
        br#" AND (p.post_mime_type = 'image/jpeg') "#,
    ),
    (
        br#"s:7:"image/*";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:7:"image/*";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:11:"image,video";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%' OR post_mime_type LIKE 'video/%') "#,
    ),
    (
        br#"s:11:"image,video";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%' OR p.post_mime_type LIKE 'video/%') "#,
    ),
    (
        br#"s:14:"image, video ,";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%' OR post_mime_type LIKE 'video/%') "#,
    ),
    (
        br#"s:14:"image, video ,";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%' OR p.post_mime_type LIKE 'video/%') "#,
    ),
    (
        br#"s:1:"*";"#,
        br#""#,
        br#" AND (post_mime_type LIKE '%') "#,
    ),
    (
        br#"s:1:"*";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE '%') "#,
    ),
    (br#"s:0:"";"#, br#""#, br#""#),
    (br#"s:0:"";"#, br#"p"#, br#""#),
    (
        br#"s:6:"image/";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:6:"image/";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%') "#,
    ),
    (
        br#"s:12:"ima ge/jp eg";"#,
        br#""#,
        br#" AND (post_mime_type = 'image/jpeg') "#,
    ),
    (
        br#"s:12:"ima ge/jp eg";"#,
        br#"p"#,
        br#" AND (p.post_mime_type = 'image/jpeg') "#,
    ),
    (
        br#"s:6:"a*b**c";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'a%b%c') "#,
    ),
    (
        br#"s:6:"a*b**c";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'a%b%c') "#,
    ),
    (
        br#"s:14:"text/plain+xml";"#,
        br#""#,
        br#" AND (post_mime_type = 'text/plain+xml') "#,
    ),
    (
        br#"s:14:"text/plain+xml";"#,
        br#"p"#,
        br#" AND (p.post_mime_type = 'text/plain+xml') "#,
    ),
    (
        br#"a:2:{i:0;s:5:"image";i:1;s:9:"audio/mp3";}"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'image/%' OR post_mime_type = 'audio/mp3') "#,
    ),
    (
        br#"a:2:{i:0;s:5:"image";i:1;s:9:"audio/mp3";}"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'image/%' OR p.post_mime_type = 'audio/mp3') "#,
    ),
    (
        br#"s:24:"application/vnd.ms-excel";"#,
        br#""#,
        br#" AND (post_mime_type = 'application/vnd.ms-excel') "#,
    ),
    (
        br#"s:24:"application/vnd.ms-excel";"#,
        br#"p"#,
        br#" AND (p.post_mime_type = 'application/vnd.ms-excel') "#,
    ),
    (
        br#"s:2:"x/";"#,
        br#""#,
        br#" AND (post_mime_type LIKE 'x/%') "#,
    ),
    (
        br#"s:2:"x/";"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE 'x/%') "#,
    ),
    (br#"a:0:{}"#, br#""#, br#""#),
    (br#"a:0:{}"#, br#"p"#, br#""#),
    (br#"a:2:{i:0;s:0:"";i:1;s:5:"image";}"#, br#""#, br#""#),
    (br#"a:2:{i:0;s:0:"";i:1;s:5:"image";}"#, br#"p"#, br#""#),
    (
        br#"a:2:{i:0;i:7;i:1;s:5:"video";}"#,
        br#""#,
        br#" AND (post_mime_type LIKE '7/%' OR post_mime_type LIKE 'video/%') "#,
    ),
    (
        br#"a:2:{i:0;i:7;i:1;s:5:"video";}"#,
        br#"p"#,
        br#" AND (p.post_mime_type LIKE '7/%' OR p.post_mime_type LIKE 'video/%') "#,
    ),
];

const MATCH: &[(&[u8], &[u8], &[u8])] = &[
    (br#"s:5:"image";"#, br#"a:2:{i:0;s:10:"image/jpeg";i:1;s:9:"video/mp4";}"#, br#"a:1:{s:5:"image";a:1:{i:0;s:10:"image/jpeg";}}"#),
    (br#"s:11:"image,video";"#, br#"s:31:"image/png, video/mp4,audio/mpeg";"#, br#"a:2:{s:5:"video";a:1:{i:0;s:9:"video/mp4";}s:5:"image";a:1:{i:0;s:9:"image/png";}}"#),
    (br#"a:3:{i:0;s:5:"image";i:1;s:9:"video/mp4";i:2;s:5:"audio";}"#, br#"a:4:{i:0;s:10:"image/jpeg";i:1;s:9:"video/mp4";i:2;s:10:"audio/mpeg";i:3;s:9:"image/png";}"#, br#"a:3:{s:5:"audio";a:1:{i:0;s:10:"audio/mpeg";}s:9:"video/mp4";a:1:{i:0;s:9:"video/mp4";}s:5:"image";a:2:{i:0;s:10:"image/jpeg";i:1;s:9:"image/png";}}"#),
    (br#"a:2:{i:0;s:7:"image/*";i:1;s:5:"*/mp4";}"#, br#"a:2:{i:0;s:10:"image/jpeg";i:1;s:9:"video/mp4";}"#, br#"a:2:{s:5:"*/mp4";a:1:{i:0;s:9:"video/mp4";}s:7:"image/*";a:1:{i:0;s:10:"image/jpeg";}}"#),
    (br#"s:24:"application/vnd.ms-excel";"#, br#"a:2:{i:0;s:24:"application/vnd.ms-excel";i:1;s:15:"application/pdf";}"#, br#"a:1:{s:24:"application/vnd.ms-excel";a:1:{i:0;s:24:"application/vnd.ms-excel";}}"#),
    (br#"a:2:{i:0;s:5:"video";i:1;s:5:"image";}"#, br#"a:3:{i:0;s:10:"image/jpeg";i:1;s:9:"video/mp4";i:2;s:10:"image/jpeg";}"#, br#"a:2:{s:5:"image";a:1:{i:0;s:10:"image/jpeg";}s:5:"video";a:1:{i:0;s:9:"video/mp4";}}"#),
    (br#"a:2:{i:0;s:5:"image";i:5;s:4:"text";}"#, br#"a:2:{i:0;s:10:"text/plain";i:1;s:9:"image/gif";}"#, br#"a:2:{s:4:"text";a:1:{i:0;s:10:"text/plain";}s:5:"image";a:1:{i:0;s:9:"image/gif";}}"#),
    (br#"s:0:"";"#, br#"a:1:{i:0;s:10:"image/jpeg";}"#, br#"a:1:{s:0:"";a:1:{i:0;s:10:"image/jpeg";}}"#),
    (br#"a:7:{i:0;s:5:"image";i:1;s:5:"audio";i:2;s:5:"video";i:3;s:11:"application";i:4;s:4:"text";i:5;s:4:"font";i:6;s:5:"model";}"#, br#"a:18:{i:0;s:10:"image/jpeg";i:1;s:10:"audio/mpeg";i:2;s:9:"video/mp4";i:3;s:15:"application/pdf";i:4;s:10:"text/plain";i:5;s:9:"font/woff";i:6;s:15:"model/gltf+json";i:7;s:9:"image/png";i:8;s:9:"video/ogg";i:9;s:8:"text/csv";i:10;s:15:"application/zip";i:11;s:9:"audio/ogg";i:12;s:10:"image/webp";i:13;s:8:"font/ttf";i:14;s:9:"text/html";i:15;s:16:"application/json";i:16;s:10:"video/webm";i:17;s:9:"image/gif";}"#, br#"a:7:{s:5:"video";a:3:{i:0;s:9:"video/mp4";i:1;s:9:"video/ogg";i:2;s:10:"video/webm";}s:5:"audio";a:2:{i:0;s:10:"audio/mpeg";i:1;s:9:"audio/ogg";}s:5:"image";a:4:{i:0;s:10:"image/jpeg";i:1;s:9:"image/png";i:2;s:10:"image/webp";i:3;s:9:"image/gif";}s:11:"application";a:3:{i:0;s:15:"application/pdf";i:1;s:15:"application/zip";i:2;s:16:"application/json";}s:4:"font";a:2:{i:0;s:9:"font/woff";i:1;s:8:"font/ttf";}s:4:"text";a:3:{i:0;s:10:"text/plain";i:1;s:8:"text/csv";i:2;s:9:"text/html";}s:5:"model";a:1:{i:0;s:15:"model/gltf+json";}}"#),
    (br#"a:3:{i:0;s:3:"123";i:1;s:5:"image";i:2;s:3:"a.b";}"#, br#"a:5:{i:0;s:5:"123/x";i:1;s:3:"123";i:2;s:9:"image/png";i:3;s:5:"axb/c";i:4;s:5:"a.b/c";}"#, br#"a:3:{s:3:"a.b";a:1:{i:0;s:5:"a.b/c";}s:5:"image";a:1:{i:0;s:9:"image/png";}i:123;a:2:{i:0;s:5:"123/x";i:1;s:3:"123";}}"#),
    (br#"a:2:{i:0;i:3;i:1;s:5:"image";}"#, br#"a:2:{i:0;s:3:"3/x";i:1;s:9:"image/png";}"#, br#"a:2:{s:5:"image";a:1:{i:0;s:9:"image/png";}i:3;a:1:{i:0;s:3:"3/x";}}"#),
    (br#"N;"#, br#"a:1:{i:0;s:9:"image/png";}"#, br#"a:0:{}"#),
    (br#"s:5:"image";"#, br#"s:9:"image/png";"#, br#"a:1:{s:5:"image";a:1:{i:0;s:9:"image/png";}}"#),
];

#[test]
fn post_mime_type_where_matches_stock() {
    for (types, alias, expected) in WHERE {
        let got = post_mime_type_where(&value(types), alias);
        assert_eq!(
            String::from_utf8_lossy(&got),
            String::from_utf8_lossy(expected),
            "wp_post_mime_type_where( {} , {:?} )",
            String::from_utf8_lossy(types),
            String::from_utf8_lossy(alias)
        );
    }
}

#[test]
fn match_mime_types_matches_stock() {
    for (wildcard, real, expected) in MATCH {
        let got = match_mime_types(&value(wildcard), &value(real)).expect("no object to cast");
        assert_eq!(
            got,
            value(expected),
            "wp_match_mime_types( {} , {} )",
            String::from_utf8_lossy(wildcard),
            String::from_utf8_lossy(real)
        );
    }
}
