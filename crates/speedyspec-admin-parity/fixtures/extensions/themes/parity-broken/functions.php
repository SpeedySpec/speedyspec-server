<?php
// Fails as the theme loads: calls a function no one defines. Only on a parity scenario's request, so that signing in
// (and the scenarios after one that activates this theme, which put the active theme back first) still work.
//
// What this proves is narrow: every theme scenario puts the active theme back (`setup`) before the theme loads, and
// switch_theme() never loads the new theme's functions.php, so no recorded answer shows this fatal. The theme is an
// installed, inactive theme with a broken functions.php that activation and deletion act on.
if ( isset( $_SERVER['HTTP_X_PARITY_REQUEST'] ) ) {
	parity_broken_undefined_function();
}
