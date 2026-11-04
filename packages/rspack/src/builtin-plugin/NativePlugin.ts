import path from 'node:path';

import {
  BuiltinPluginName,
  type RawNativePluginOptions,
} from '@rspack/binding';

import type { Compiler } from '../Compiler';
import { create } from './base';

export type NativePluginOptions = {
  /**
   * Path of the plugin's dynamic library (.dylib / .so / .dll), absolute or
   * relative to `context`.
   */
  path: string;
  /** Options passed to the plugin's init as JSON. */
  options?: unknown;
};

/**
 * Loads an Rspack plugin compiled to a native dynamic library and talks to it
 * over a C ABI. See `rspack_native.h` in `rspack_native_sdk`.
 *
 * Note: This plugin is a proof of concept.
 */
export const NativePlugin = create(
  BuiltinPluginName.NativePlugin,
  function (
    this: Compiler,
    { path: libraryPath, options }: NativePluginOptions,
  ): RawNativePluginOptions {
    return {
      path: path.resolve(this.context, libraryPath),
      options: options === undefined ? undefined : JSON.stringify(options),
    };
  },
);
