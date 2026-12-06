<?php
// Fails as the theme loads: calls a function no one defines. Only on a parity scenario's request, so that signing in
// (and the scenarios after one that activates this theme, which put the active theme back first) still work.
if ( isset( $_SERVER['HTTP_X_PARITY_REQUEST'] ) ) {
	parity_broken_undefined_function();
}
