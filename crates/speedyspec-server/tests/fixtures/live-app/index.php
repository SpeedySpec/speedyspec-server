<?php
// A live app for tests/live.rs. A handshake (a GET with X-SS-Live) is accepted with the first offered protocol,
// except under /denied/. Each relayed message (a POST) is echoed, unless it is one of the commands below. Every
// request's X-SS-Live* and Authorization headers are appended to wp-content/requests, one JSON line each, with the
// first 64 bytes of its body and the time it started (`t`); a `sleep…` message appends a second line (`done`, its
// body) when it ends.
$body = file_get_contents('php://input');
$headers = [];
foreach ($_SERVER as $name => $value) {
    if (strpos($name, 'HTTP_X_SS_LIVE') === 0 || $name === 'HTTP_AUTHORIZATION') {
        $headers[$name] = $value;
    }
}
file_put_contents(
    WP_CONTENT_DIR . '/requests',
    json_encode(['method' => $_SERVER['REQUEST_METHOD'], 'uri' => $_SERVER['REQUEST_URI'], 'headers' => $headers, 'body' => substr($body, 0, 64), 't' => microtime(true)]) . "\n",
    FILE_APPEND
);

$live = $_SERVER['HTTP_X_SS_LIVE'] ?? '';
if ($_SERVER['REQUEST_METHOD'] === 'GET') {
    if ($live === '') {
        echo 'live app';
        return;
    }
    if (strpos($_SERVER['REQUEST_URI'], '/denied/') !== false) {
        http_response_code(401);
        header('Content-Type: application/json');
        echo '{"code":"denied"}';
        return;
    }
    $offered = array_map('trim', explode(',', $_SERVER['HTTP_X_SS_LIVE_PROTOCOLS'] ?? ''));
    header('X-SS-Live-Accept: ' . $offered[0]);
    return;
}

switch ($body) {
    case 'logout':
        http_response_code(401);
        return;
    case 'forbid':
        http_response_code(403);
        return;
    case 'fail':
        http_response_code(500);
        return;
    case 'silent':
        http_response_code(204);
        return;
    case 'auth':
        echo $_SERVER['HTTP_AUTHORIZATION'] ?? '';
        return;
}
if (strpos($body, 'sleep') === 0) {
    sleep(1);
    file_put_contents(WP_CONTENT_DIR . '/requests', json_encode(['done' => $body, 't' => microtime(true)]) . "\n", FILE_APPEND);
}
header('Content-Type: application/json');
echo $body;
