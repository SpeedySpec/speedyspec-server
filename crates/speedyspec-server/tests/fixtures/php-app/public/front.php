<?php

declare(strict_types=1);

// Whether this worker runs behind the PHP runtime's front: the server writes the front's settings into the
// environment of a front app alone (the worker keeps the front key itself out of its environment).
echo getenv('SPEEDYSPEC_FRONT_INTERNAL_LISTEN') === false ? 'pool' : 'front';
