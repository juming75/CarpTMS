// ESLint v9 Flat Config
import pluginVue from 'eslint-plugin-vue'
import tseslint from 'typescript-eslint'
import { createConfig } from '@vue/eslint-config-typescript'
import prettierConfig from '@vue/eslint-config-prettier'

export default tseslint.config(
  // Global ignores
  {
    ignores: [
      '**/dist/**',
      '**/dist_electron/**',
      '**/node_modules/**',
      '**/.vite/**',
      '**/coverage/**',
      '*.min.*',
      // openapi-typescript 生成物，不参与 lint（格式由生成器决定）
      'src/types/generated/**',
    ],
  },

  // Base TS + Vue recommended configs
  ...createConfig({ extends: ['recommended'] }),
  ...pluginVue.configs['flat/recommended'],

  // Project-specific rules
  {
    files: ['src/**/*.{ts,vue}'],
    rules: {
      'no-console': ['warn', { allow: ['warn', 'error'] }],
      'no-unused-vars': 'off',
      '@typescript-eslint/no-unused-vars': [
        'warn',
        { argsIgnorePattern: '^_', varsIgnorePattern: '^_', ignoreRestSiblings: true },
      ],
      '@typescript-eslint/no-explicit-any': 'warn',
      '@typescript-eslint/consistent-type-definitions': ['error', 'interface'],
      'vue/require-default-prop': 'off',
      'vue/multi-word-component-names': 'off',
    },
  },

  // Prettier (must be last)
  prettierConfig,
)
