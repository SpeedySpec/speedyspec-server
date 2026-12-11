<?php

declare(strict_types=1);

// Who started this worker (its starter names itself in SPEEDYSPEC_PARENT_PID): the server, for its own pool, or the
// PHP runtime's front. The front's settings never reach a worker's environment, so the starter is the marker.
echo (string) getenv('SPEEDYSPEC_PARENT_PID');
