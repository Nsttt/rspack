import { banner } from './banner.js';
import greeting from './greeting.txt';
import answer from 'go:answer';

let analytics = 'loaded';
try {
  require('ignore:analytics');
} catch {
  analytics = 'ignored';
}

export { analytics, answer, banner, greeting };
export const loadLazy = () => import('./lazy.js');
