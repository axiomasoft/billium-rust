<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\SignedTransport;
use Illuminate\Contracts\Config\Repository;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Http\Client\Factory;
use Illuminate\Support\ServiceProvider;
use InvalidArgumentException;

final class BilliumServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->mergeConfigFrom(__DIR__.'/../config/billium.php', 'billium');
        $this->app->singleton(LedgerClient::class, static function (Application $app): LedgerClient {
            $config = $app->make(Repository::class);
            $read = static function (string $key) use ($config): string {
                $value = $config->get('billium.'.$key);
                if (!is_string($value) || $value === '') {
                    throw new InvalidArgumentException("Missing Billium configuration billium.{$key}.");
                }

                return $value;
            };

            return new LedgerClient(
                new SignedTransport(
                    $app->make(Factory::class),
                    $read('origin'),
                    $read('client_kid'),
                    $read('client_seed'),
                    $read('server_kid'),
                    $read('server_public_key'),
                ),
                $read('installation_ref'),
                $read('environment'),
                $read('seller_ref'),
            );
        });
    }
}
