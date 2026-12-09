<?php

declare(strict_types=1);

use Billium\Core\Data\Modules\CompatibilityInput;
use Billium\Core\Data\Modules\InstalledCheckpoint;
use Billium\Core\Data\Modules\ModuleManifest;
use Billium\Core\Internal\Modules\ModuleCatalog;

require $argv[1].'/vendor/autoload.php';

$document = json_decode(file_get_contents($argv[1].'/packages/core/resources/modules.json'), true, flags: JSON_THROW_ON_ERROR);
$manifest = ModuleManifest::fromArray($document);
$catalog = new ModuleCatalog($manifest);
$results = [];
foreach (json_decode(stream_get_contents(STDIN), true, flags: JSON_THROW_ON_ERROR) as $input) {
    $checkpoints = [];
    foreach ($input['modules'] as $module) {
        $descriptor = $manifest->descriptor($module);
        $checkpoints[$module] = new InstalledCheckpoint(
            $module,
            $descriptor->currentSchemaVersion,
            array_column($descriptor->migrationIdentities, 'id'),
        );
    }
    $result = $catalog->check(new CompatibilityInput($input['profile'], $input['modules'], $input['ports'], $checkpoints));
    $results[$input['profile']] = $result->isReady()
        ? ['order' => $result->bootOrder]
        : ['findings' => array_map(static fn ($finding) => [
            'code' => $finding->code->value,
            'subject' => $finding->moduleId,
        ], $result->findings)];
}
echo json_encode($results, JSON_THROW_ON_ERROR), PHP_EOL;
