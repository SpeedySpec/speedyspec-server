<?php
// Reads and overwrites variables of whatever scope includes it: wp_get_l10n_php_file_data() must include it in a
// scope of its own, as WordPress's function does.
$GLOBALS['speedyspec_scope_seen'] = array( isset( $data ) ? $data : null, isset( $this ) );
$data = 'inner';
return array( 'project-id-version' => 'scope', 'messages' => array() );
