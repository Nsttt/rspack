import greeting from 'custom:greeting';
import { banner } from './banner.js';

let analytics = 'loaded';
try {
  require('ignore:analytics');
} catch {
  analytics = 'ignored';
}

export { analytics, banner, greeting };
export const loadLazy = () => import('./lazy.js');
