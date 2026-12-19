import { expect, it } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview } from '../../src/shared/types';

type PrivateController = {
  applyOriginalLocation(review: OriginalReview): void;
  applyOriginalLocations(reviews: OriginalReview[]): void;
};
it.each([false, true])('bulk recovery matches sequential original-location updates including chained moves (publication metadata: %s)', (publicationMetadata) => {
  const create = () => {
    const model = new AppController();
    model.files = [
      {
        id: 'one',
        path: 'E:\\in\\one.png',
        name: 'one.png',
        directory: 'E:\\in',
        extension: '.png',
        size: 1
      },
      {
        id: 'two',
        path: 'E:\\in\\two.png',
        name: 'two.png',
        directory: 'E:\\in',
        extension: '.png',
        size: 1
      }
    ];
    model.selectedId = 'two';
    model.results = {
      one: { name: 'one.png', status: 'success', publicationId: publicationMetadata ? 'publication-one' : undefined },
      two: { name: 'two.png', status: 'success', publicationId: publicationMetadata ? 'publication-two' : undefined }
    };
    return model;
  };
  const reviews: OriginalReview[] = [
    {
      id: 'a',
      fileId: 'one',
      sourcePath: 'E:\\in\\one.png',
      outputPath: 'one.jxl',
      destinationPath: 'E:\\moved\\one.png',
      status: 'moved',
      reasons: [],
      message: 'moved'
    },
    {
      id: 'b',
      fileId: 'other',
      sourcePath: 'E:\\moved\\one.png',
      outputPath: 'one.jxl',
      destinationPath: 'E:\\later\\one.png',
      status: 'moved',
      reasons: [],
      message: 'moved again'
    },
    {
      id: 'c',
      fileId: 'two',
      sourcePath: 'E:\\in\\two.png',
      outputPath: 'two.jxl',
      status: 'archived',
      reasons: [],
      message: 'archived'
    }
  ];
  const sequential = create();
  const bulk = create();
  const seq = sequential as unknown as PrivateController;
  const batched = bulk as unknown as PrivateController;
  for (const review of reviews) seq.applyOriginalLocation(review);
  batched.applyOriginalLocations(reviews);
  expect(JSON.parse(JSON.stringify(bulk.files))).toEqual(JSON.parse(JSON.stringify(sequential.files)));
  expect(JSON.parse(JSON.stringify(bulk.results))).toEqual(JSON.parse(JSON.stringify(sequential.results)));
  expect(bulk.selectedId).toBe(sequential.selectedId);
  expect(bulk.files.map((file) => file.path)).toEqual(['E:\\later\\one.png']);
  expect(bulk.results.one.original?.id).toBe('a');
  expect(bulk.results.two.original?.id).toBe('c');
  expect(bulk.selectedId).toBe('');
});
