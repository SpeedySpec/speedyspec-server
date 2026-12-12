declare(strict_types=1);

namespace SpeedySpec\WpPlugins {
    /**
     * Stands in for `$wp_plugin_paths`: plugin directories to their real paths, kept in Rust, where
     * `plugin_basename()` and `wp_register_plugin_realpath()` read and write them. Every method is one native call.
     */
    final class PathsGlobal implements \ArrayAccess, \IteratorAggregate, \Countable
    {
        public function offsetExists(mixed $offset): bool
        {
            return Native\paths_has($offset);
        }

        public function offsetGet(mixed $offset): mixed
        {
            return Native\paths_get($offset);
        }

        public function offsetSet(mixed $offset, mixed $value): void
        {
            Native\paths_set($offset, $value);
        }

        public function offsetUnset(mixed $offset): void
        {
            Native\paths_unset($offset);
        }

        public function getIterator(): \Iterator
        {
            return new \ArrayIterator(Native\paths_all());
        }

        public function count(): int
        {
            return \count(Native\paths_all());
        }
    }

    /**
     * Installs `$wp_plugin_paths` over the Rust map.
     *
     * @internal
     */
    function install_paths_global(): void
    {
        $GLOBALS['wp_plugin_paths'] = new PathsGlobal();
    }
}
