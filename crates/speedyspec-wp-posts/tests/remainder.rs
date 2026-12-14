//! `get_extended()` and `get_post_mime_types()` (post.php, 7.2-RC2 L1091-L1112 and L3777-L3884) against stock's
//! answers, printed by running WordPress's own functions on the static PHP (the tables below).

use speedyspec_php_serialize::{PhpValue, unserialize};
use speedyspec_wp_posts::{extended, post_mime_types};
use speedyspec_wp_posts_contracts::{PostError, Translator};

fn value(serialized: &[u8]) -> PhpValue {
    unserialize(serialized).expect("a value PHP serialized")
}

/// `__()` as `T:<text>`, `_x()` as `X:<text>|<context>`, as the stock run's stubs.
struct Marked;

impl Translator for Marked {
    fn translate(&self, text: &str, context: Option<&str>) -> Result<String, PostError> {
        Ok(match context {
            None => format!("T:{text}"),
            Some(c) => format!("X:{text}|{c}"),
        })
    }
}

/// `wp_get_ext_types()` and `wp_get_mime_types()` with no filter (WordPress 7.2-RC2).
const EXT_TYPES: &[u8] = br#"a:9:{s:5:"image";a:13:{i:0;s:3:"jpg";i:1;s:4:"jpeg";i:2;s:3:"jpe";i:3;s:3:"gif";i:4;s:3:"png";i:5;s:3:"bmp";i:6;s:3:"tif";i:7;s:4:"tiff";i:8;s:3:"ico";i:9;s:4:"heic";i:10;s:4:"heif";i:11;s:4:"webp";i:12;s:4:"avif";}s:5:"audio";a:17:{i:0;s:3:"aac";i:1;s:3:"ac3";i:2;s:3:"aif";i:3;s:4:"aiff";i:4;s:4:"flac";i:5;s:3:"m3a";i:6;s:3:"m4a";i:7;s:3:"m4b";i:8;s:3:"mka";i:9;s:3:"mp1";i:10;s:3:"mp2";i:11;s:3:"mp3";i:12;s:3:"ogg";i:13;s:3:"oga";i:14;s:3:"ram";i:15;s:3:"wav";i:16;s:3:"wma";}s:5:"video";a:21:{i:0;s:3:"3g2";i:1;s:3:"3gp";i:2;s:4:"3gpp";i:3;s:3:"asf";i:4;s:3:"avi";i:5;s:4:"divx";i:6;s:2:"dv";i:7;s:3:"flv";i:8;s:3:"m4v";i:9;s:3:"mkv";i:10;s:3:"mov";i:11;s:3:"mp4";i:12;s:4:"mpeg";i:13;s:3:"mpg";i:14;s:3:"mpv";i:15;s:3:"ogm";i:16;s:3:"ogv";i:17;s:2:"qt";i:18;s:2:"rm";i:19;s:3:"vob";i:20;s:3:"wmv";}s:8:"document";a:14:{i:0;s:3:"doc";i:1;s:4:"docx";i:2;s:4:"docm";i:3;s:4:"dotm";i:4;s:3:"odt";i:5;s:5:"pages";i:6;s:3:"pdf";i:7;s:3:"xps";i:8;s:4:"oxps";i:9;s:3:"rtf";i:10;s:2:"wp";i:11;s:3:"wpd";i:12;s:3:"psd";i:13;s:3:"xcf";}s:11:"spreadsheet";a:6:{i:0;s:7:"numbers";i:1;s:3:"ods";i:2;s:3:"xls";i:3;s:4:"xlsx";i:4;s:4:"xlsm";i:5;s:4:"xlsb";}s:11:"interactive";a:11:{i:0;s:3:"swf";i:1;s:3:"key";i:2;s:3:"ppt";i:3;s:4:"pptx";i:4;s:4:"pptm";i:5;s:3:"pps";i:6;s:4:"ppsx";i:7;s:4:"ppsm";i:8;s:4:"sldx";i:9;s:4:"sldm";i:10;s:3:"odp";}s:4:"text";a:4:{i:0;s:3:"asc";i:1;s:3:"csv";i:2;s:3:"tsv";i:3;s:3:"txt";}s:7:"archive";a:12:{i:0;s:3:"bz2";i:1;s:3:"cab";i:2;s:3:"dmg";i:3;s:2:"gz";i:4;s:3:"rar";i:5;s:3:"sea";i:6;s:3:"sit";i:7;s:3:"sqx";i:8;s:3:"tar";i:9;s:3:"tgz";i:10;s:3:"zip";i:11;s:2:"7z";}s:4:"code";a:5:{i:0;s:3:"css";i:1;s:3:"htm";i:2;s:4:"html";i:3;s:3:"php";i:4;s:2:"js";}}"#;
const MIME_TYPES: &[u8] = br#"a:98:{s:12:"jpg|jpeg|jpe";s:10:"image/jpeg";s:3:"gif";s:9:"image/gif";s:3:"png";s:9:"image/png";s:3:"bmp";s:9:"image/bmp";s:8:"tiff|tif";s:10:"image/tiff";s:4:"webp";s:10:"image/webp";s:4:"avif";s:10:"image/avif";s:3:"ico";s:12:"image/x-icon";s:4:"heic";s:10:"image/heic";s:4:"heif";s:10:"image/heif";s:5:"heics";s:19:"image/heic-sequence";s:5:"heifs";s:19:"image/heif-sequence";s:7:"asf|asx";s:14:"video/x-ms-asf";s:3:"wmv";s:14:"video/x-ms-wmv";s:3:"wmx";s:14:"video/x-ms-wmx";s:2:"wm";s:13:"video/x-ms-wm";s:3:"avi";s:9:"video/avi";s:4:"divx";s:10:"video/divx";s:3:"flv";s:11:"video/x-flv";s:6:"mov|qt";s:15:"video/quicktime";s:12:"mpeg|mpg|mpe";s:10:"video/mpeg";s:7:"mp4|m4v";s:9:"video/mp4";s:3:"ogv";s:9:"video/ogg";s:4:"webm";s:10:"video/webm";s:3:"mkv";s:16:"video/x-matroska";s:8:"3gp|3gpp";s:10:"video/3gpp";s:8:"3g2|3gp2";s:11:"video/3gpp2";s:18:"txt|asc|c|cc|h|srt";s:10:"text/plain";s:3:"csv";s:8:"text/csv";s:3:"tsv";s:25:"text/tab-separated-values";s:3:"ics";s:13:"text/calendar";s:3:"rtx";s:13:"text/richtext";s:3:"css";s:8:"text/css";s:8:"htm|html";s:9:"text/html";s:3:"vtt";s:8:"text/vtt";s:4:"dfxp";s:20:"application/ttaf+xml";s:11:"mp3|m4a|m4b";s:10:"audio/mpeg";s:3:"aac";s:9:"audio/aac";s:6:"ra|ram";s:17:"audio/x-realaudio";s:9:"wav|x-wav";s:9:"audio/wav";s:7:"ogg|oga";s:9:"audio/ogg";s:4:"flac";s:10:"audio/flac";s:8:"mid|midi";s:10:"audio/midi";s:3:"wma";s:14:"audio/x-ms-wma";s:3:"wax";s:14:"audio/x-ms-wax";s:3:"mka";s:16:"audio/x-matroska";s:3:"rtf";s:15:"application/rtf";s:2:"js";s:22:"application/javascript";s:3:"pdf";s:15:"application/pdf";s:3:"swf";s:29:"application/x-shockwave-flash";s:5:"class";s:16:"application/java";s:3:"tar";s:17:"application/x-tar";s:3:"zip";s:15:"application/zip";s:7:"gz|gzip";s:18:"application/x-gzip";s:3:"rar";s:15:"application/rar";s:2:"7z";s:27:"application/x-7z-compressed";s:3:"exe";s:24:"application/x-msdownload";s:3:"psd";s:24:"application/octet-stream";s:3:"xcf";s:24:"application/octet-stream";s:3:"doc";s:18:"application/msword";s:11:"pot|pps|ppt";s:29:"application/vnd.ms-powerpoint";s:3:"wri";s:24:"application/vnd.ms-write";s:15:"xla|xls|xlt|xlw";s:24:"application/vnd.ms-excel";s:3:"mdb";s:25:"application/vnd.ms-access";s:3:"mpp";s:26:"application/vnd.ms-project";s:4:"docx";s:71:"application/vnd.openxmlformats-officedocument.wordprocessingml.document";s:4:"docm";s:48:"application/vnd.ms-word.document.macroEnabled.12";s:4:"dotx";s:71:"application/vnd.openxmlformats-officedocument.wordprocessingml.template";s:4:"dotm";s:48:"application/vnd.ms-word.template.macroEnabled.12";s:4:"xlsx";s:65:"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";s:4:"xlsm";s:46:"application/vnd.ms-excel.sheet.macroEnabled.12";s:4:"xlsb";s:53:"application/vnd.ms-excel.sheet.binary.macroEnabled.12";s:4:"xltx";s:68:"application/vnd.openxmlformats-officedocument.spreadsheetml.template";s:4:"xltm";s:49:"application/vnd.ms-excel.template.macroEnabled.12";s:4:"xlam";s:46:"application/vnd.ms-excel.addin.macroEnabled.12";s:4:"pptx";s:73:"application/vnd.openxmlformats-officedocument.presentationml.presentation";s:4:"pptm";s:58:"application/vnd.ms-powerpoint.presentation.macroEnabled.12";s:4:"ppsx";s:70:"application/vnd.openxmlformats-officedocument.presentationml.slideshow";s:4:"ppsm";s:55:"application/vnd.ms-powerpoint.slideshow.macroEnabled.12";s:4:"potx";s:69:"application/vnd.openxmlformats-officedocument.presentationml.template";s:4:"potm";s:54:"application/vnd.ms-powerpoint.template.macroEnabled.12";s:4:"ppam";s:51:"application/vnd.ms-powerpoint.addin.macroEnabled.12";s:4:"sldx";s:66:"application/vnd.openxmlformats-officedocument.presentationml.slide";s:4:"sldm";s:51:"application/vnd.ms-powerpoint.slide.macroEnabled.12";s:28:"onetoc|onetoc2|onetmp|onepkg";s:19:"application/onenote";s:4:"oxps";s:16:"application/oxps";s:3:"xps";s:30:"application/vnd.ms-xpsdocument";s:3:"odt";s:39:"application/vnd.oasis.opendocument.text";s:3:"odp";s:47:"application/vnd.oasis.opendocument.presentation";s:3:"ods";s:46:"application/vnd.oasis.opendocument.spreadsheet";s:3:"odg";s:43:"application/vnd.oasis.opendocument.graphics";s:3:"odc";s:40:"application/vnd.oasis.opendocument.chart";s:3:"odb";s:43:"application/vnd.oasis.opendocument.database";s:3:"odf";s:42:"application/vnd.oasis.opendocument.formula";s:6:"wp|wpd";s:23:"application/wordperfect";s:3:"key";s:29:"application/vnd.apple.keynote";s:7:"numbers";s:29:"application/vnd.apple.numbers";s:5:"pages";s:27:"application/vnd.apple.pages";}"#;
/// `get_post_mime_types()` over those lists, `__()` as `T:<text>` and `_x()` as `X:<text>|<context>`.
const POST_MIME_TYPES: &[u8] = br#"a:6:{s:5:"image";a:3:{i:0;s:8:"T:Images";i:1;s:15:"T:Manage Images";i:2;a:6:{i:0;s:37:"Image <span class="count">(%s)</span>";i:1;s:38:"Images <span class="count">(%s)</span>";s:8:"singular";s:37:"Image <span class="count">(%s)</span>";s:6:"plural";s:38:"Images <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:5:"audio";a:3:{i:0;s:23:"X:Audio|file type group";i:1;s:14:"T:Manage Audio";i:2;a:6:{i:0;s:37:"Audio <span class="count">(%s)</span>";i:1;s:37:"Audio <span class="count">(%s)</span>";s:8:"singular";s:37:"Audio <span class="count">(%s)</span>";s:6:"plural";s:37:"Audio <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:5:"video";a:3:{i:0;s:23:"X:Video|file type group";i:1;s:14:"T:Manage Video";i:2;a:6:{i:0;s:37:"Video <span class="count">(%s)</span>";i:1;s:37:"Video <span class="count">(%s)</span>";s:8:"singular";s:37:"Video <span class="count">(%s)</span>";s:6:"plural";s:37:"Video <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:385:"application/msword,application/vnd.openxmlformats-officedocument.wordprocessingml.document,application/vnd.ms-word.document.macroEnabled.12,application/vnd.ms-word.template.macroEnabled.12,application/vnd.oasis.opendocument.text,application/vnd.apple.pages,application/pdf,application/vnd.ms-xpsdocument,application/oxps,application/rtf,application/wordperfect,application/octet-stream";a:3:{i:0;s:11:"T:Documents";i:1;s:18:"T:Manage Documents";i:2;a:6:{i:0;s:40:"Document <span class="count">(%s)</span>";i:1;s:41:"Documents <span class="count">(%s)</span>";s:8:"singular";s:40:"Document <span class="count">(%s)</span>";s:6:"plural";s:41:"Documents <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:268:"application/vnd.apple.numbers,application/vnd.oasis.opendocument.spreadsheet,application/vnd.ms-excel,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,application/vnd.ms-excel.sheet.macroEnabled.12,application/vnd.ms-excel.sheet.binary.macroEnabled.12";a:3:{i:0;s:14:"T:Spreadsheets";i:1;s:21:"T:Manage Spreadsheets";i:2;a:6:{i:0;s:43:"Spreadsheet <span class="count">(%s)</span>";i:1;s:44:"Spreadsheets <span class="count">(%s)</span>";s:8:"singular";s:43:"Spreadsheet <span class="count">(%s)</span>";s:6:"plural";s:44:"Spreadsheets <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:96:"application/x-gzip,application/rar,application/x-tar,application/zip,application/x-7z-compressed";a:3:{i:0;s:26:"X:Archives|file type group";i:1;s:17:"T:Manage Archives";i:2;a:6:{i:0;s:39:"Archive <span class="count">(%s)</span>";i:1;s:40:"Archives <span class="count">(%s)</span>";s:8:"singular";s:39:"Archive <span class="count">(%s)</span>";s:6:"plural";s:40:"Archives <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}}"#;
const EXT_TYPES_EDITED: &[u8] = br#"a:8:{s:5:"image";a:13:{i:0;s:3:"jpg";i:1;s:4:"jpeg";i:2;s:3:"jpe";i:3;s:3:"gif";i:4;s:3:"png";i:5;s:3:"bmp";i:6;s:3:"tif";i:7;s:4:"tiff";i:8;s:3:"ico";i:9;s:4:"heic";i:10;s:4:"heif";i:11;s:4:"webp";i:12;s:4:"avif";}s:5:"audio";a:17:{i:0;s:3:"aac";i:1;s:3:"ac3";i:2;s:3:"aif";i:3;s:4:"aiff";i:4;s:4:"flac";i:5;s:3:"m3a";i:6;s:3:"m4a";i:7;s:3:"m4b";i:8;s:3:"mka";i:9;s:3:"mp1";i:10;s:3:"mp2";i:11;s:3:"mp3";i:12;s:3:"ogg";i:13;s:3:"oga";i:14;s:3:"ram";i:15;s:3:"wav";i:16;s:3:"wma";}s:5:"video";a:21:{i:0;s:3:"3g2";i:1;s:3:"3gp";i:2;s:4:"3gpp";i:3;s:3:"asf";i:4;s:3:"avi";i:5;s:4:"divx";i:6;s:2:"dv";i:7;s:3:"flv";i:8;s:3:"m4v";i:9;s:3:"mkv";i:10;s:3:"mov";i:11;s:3:"mp4";i:12;s:4:"mpeg";i:13;s:3:"mpg";i:14;s:3:"mpv";i:15;s:3:"ogm";i:16;s:3:"ogv";i:17;s:2:"qt";i:18;s:2:"rm";i:19;s:3:"vob";i:20;s:3:"wmv";}s:8:"document";a:15:{i:0;s:3:"doc";i:1;s:4:"docx";i:2;s:4:"docm";i:3;s:4:"dotm";i:4;s:3:"odt";i:5;s:5:"pages";i:6;s:3:"pdf";i:7;s:3:"xps";i:8;s:4:"oxps";i:9;s:3:"rtf";i:10;s:2:"wp";i:11;s:3:"wpd";i:12;s:3:"psd";i:13;s:3:"xcf";i:14;s:4:"xlsx";}s:11:"interactive";a:11:{i:0;s:3:"swf";i:1;s:3:"key";i:2;s:3:"ppt";i:3;s:4:"pptx";i:4;s:4:"pptm";i:5;s:3:"pps";i:6;s:4:"ppsx";i:7;s:4:"ppsm";i:8;s:4:"sldx";i:9;s:4:"sldm";i:10;s:3:"odp";}s:4:"text";a:4:{i:0;s:3:"asc";i:1;s:3:"csv";i:2;s:3:"tsv";i:3;s:3:"txt";}s:7:"archive";a:12:{i:0;s:3:"bz2";i:1;s:3:"cab";i:2;s:3:"dmg";i:3;s:2:"gz";i:4;s:3:"rar";i:5;s:3:"sea";i:6;s:3:"sit";i:7;s:3:"sqx";i:8;s:3:"tar";i:9;s:3:"tgz";i:10;s:3:"zip";i:11;s:2:"7z";}s:4:"code";a:5:{i:0;s:3:"css";i:1;s:3:"htm";i:2;s:4:"html";i:3;s:3:"php";i:4;s:2:"js";}}"#;
const POST_MIME_TYPES_EDITED: &[u8] = br#"a:5:{s:5:"image";a:3:{i:0;s:8:"T:Images";i:1;s:15:"T:Manage Images";i:2;a:6:{i:0;s:37:"Image <span class="count">(%s)</span>";i:1;s:38:"Images <span class="count">(%s)</span>";s:8:"singular";s:37:"Image <span class="count">(%s)</span>";s:6:"plural";s:38:"Images <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:5:"audio";a:3:{i:0;s:23:"X:Audio|file type group";i:1;s:14:"T:Manage Audio";i:2;a:6:{i:0;s:37:"Audio <span class="count">(%s)</span>";i:1;s:37:"Audio <span class="count">(%s)</span>";s:8:"singular";s:37:"Audio <span class="count">(%s)</span>";s:6:"plural";s:37:"Audio <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:5:"video";a:3:{i:0;s:23:"X:Video|file type group";i:1;s:14:"T:Manage Video";i:2;a:6:{i:0;s:37:"Video <span class="count">(%s)</span>";i:1;s:37:"Video <span class="count">(%s)</span>";s:8:"singular";s:37:"Video <span class="count">(%s)</span>";s:6:"plural";s:37:"Video <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:451:"application/msword,application/vnd.openxmlformats-officedocument.wordprocessingml.document,application/vnd.ms-word.document.macroEnabled.12,application/vnd.ms-word.template.macroEnabled.12,application/vnd.oasis.opendocument.text,application/vnd.apple.pages,application/pdf,application/vnd.ms-xpsdocument,application/oxps,application/rtf,application/wordperfect,application/octet-stream,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";a:3:{i:0;s:11:"T:Documents";i:1;s:18:"T:Manage Documents";i:2;a:6:{i:0;s:40:"Document <span class="count">(%s)</span>";i:1;s:41:"Documents <span class="count">(%s)</span>";s:8:"singular";s:40:"Document <span class="count">(%s)</span>";s:6:"plural";s:41:"Documents <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}s:96:"application/x-gzip,application/rar,application/x-tar,application/zip,application/x-7z-compressed";a:3:{i:0;s:26:"X:Archives|file type group";i:1;s:17:"T:Manage Archives";i:2;a:6:{i:0;s:39:"Archive <span class="count">(%s)</span>";i:1;s:40:"Archives <span class="count">(%s)</span>";s:8:"singular";s:39:"Archive <span class="count">(%s)</span>";s:6:"plural";s:40:"Archives <span class="count">(%s)</span>";s:7:"context";N;s:6:"domain";N;}}}"#;
const STATUSES: [&[u8]; 3] = [br#"a:4:{s:5:"draft";s:7:"T:Draft";s:7:"pending";s:16:"T:Pending Review";s:7:"private";s:9:"T:Private";s:7:"publish";s:11:"T:Published";}"#, br#"a:3:{s:5:"draft";s:7:"T:Draft";s:7:"private";s:9:"T:Private";s:7:"publish";s:11:"T:Published";}"#, br#"a:4:{s:15:"request-pending";s:24:"X:Pending|request status";s:17:"request-confirmed";s:26:"X:Confirmed|request status";s:14:"request-failed";s:23:"X:Failed|request status";s:17:"request-completed";s:26:"X:Completed|request status";}"#];

/// `( content, main, extended, more_text )`, from stock's `get_extended()`.
type ExtendedCase = (&'static [u8], &'static [u8], &'static [u8], &'static [u8]);
const EXTENDED: &[ExtendedCase] = &[
    (b"a<!--more-->b", b"a", b"b", b""),
    (b"a<!--more Read-->b", b"a", b"b", b"Read"),
    (b"  a  \n<!--more  x -->\n  b\n", b"a  ", b"b", b"x "),
    (b"no more", b"no more", b"", b""),
    (
        b"x<!--more\n-->y<!--more z-->w",
        b"x<!--more\n-->y",
        b"w",
        b"z",
    ),
    (b"line1\nline2<!--more-->b", b"line1\nline2", b"b", b""),
    (b"\t a \t", b"a \t", b"", b""),
    (b"a\n", b"a", b"", b""),
    (b"a\n\n", b"a", b"", b""),
    (b" \x0b a", b"a", b"", b""),
];

#[test]
fn get_extended_matches_stock() {
    for (content, main, rest, more) in EXTENDED {
        let parts = extended(content);
        assert_eq!(
            (
                parts.main.as_slice(),
                parts.extended.as_slice(),
                parts.more_text.as_slice()
            ),
            (*main, *rest, *more),
            "get_extended( {:?} )",
            String::from_utf8_lossy(content)
        );
    }
}

#[test]
fn post_mime_types_match_stock() {
    let got = post_mime_types(&Marked, &value(EXT_TYPES), &value(MIME_TYPES)).unwrap();
    assert_eq!(got, value(POST_MIME_TYPES));
}

#[test]
fn post_mime_types_follow_filtered_ext_types() {
    let got = post_mime_types(&Marked, &value(EXT_TYPES_EDITED), &value(MIME_TYPES)).unwrap();
    assert_eq!(got, value(POST_MIME_TYPES_EDITED));
}

#[test]
fn status_tables_match_stock() {
    use speedyspec_wp_posts::{page_statuses, post_statuses, privacy_statuses};
    let table = |rows: Vec<(&'static str, String)>| {
        PhpValue::Array(
            rows.into_iter()
                .map(|(k, v)| {
                    (
                        speedyspec_php_serialize::PhpKey::Str(k.into()),
                        PhpValue::Str(v.into_bytes()),
                    )
                })
                .collect(),
        )
    };
    assert_eq!(table(post_statuses(&Marked).unwrap()), value(STATUSES[0]));
    assert_eq!(table(page_statuses(&Marked).unwrap()), value(STATUSES[1]));
    assert_eq!(
        table(privacy_statuses(&Marked).unwrap()),
        value(STATUSES[2])
    );
}
