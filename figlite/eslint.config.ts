import { defineConfig } from 'eslint/config';
import tseslint from 'typescript-eslint';

// The types have to hold on their own: no `any`, no cast, no `!`, and every case handled.
export default defineConfig(
  { ignores: ['dist'] },
  tseslint.configs.strictTypeChecked,
  { languageOptions: { parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } } },
  {
    rules: {
      '@typescript-eslint/consistent-type-assertions': ['error', { assertionStyle: 'never' }],
      '@typescript-eslint/switch-exhaustiveness-check': ['error', { considerDefaultExhaustiveForUnions: true }],
      '@typescript-eslint/restrict-template-expressions': ['error', { allowNumber: true }],
    },
  },
  // node:test reports the promises that test() returns
  { files: ['test/**'], rules: { '@typescript-eslint/no-floating-promises': 'off' } },
);
