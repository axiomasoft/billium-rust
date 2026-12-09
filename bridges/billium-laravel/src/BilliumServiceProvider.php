<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Host\Endpoint;
use Billium\Laravel\Wire\SignedTransport;
use Illuminate\Contracts\Config\Repository;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Http\Client\Factory;
use Illuminate\Routing\Router;
use Illuminate\Support\ServiceProvider;
use InvalidArgumentException;

final class BilliumServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->mergeConfigFrom(__DIR__.'/../config/billium.php', 'billium');
        $this->app->singleton(SignedTransport::class, static function (Application $app): SignedTransport {
            $config = $app->make(Repository::class);
            return new SignedTransport(
                $app->make(Factory::class),
                self::configString($config, 'origin'),
                self::configString($config, 'client_kid'),
                self::configString($config, 'client_seed'),
                self::configString($config, 'server_kid'),
                self::configString($config, 'server_public_key'),
            );
        });
        $this->app->singleton(LedgerClient::class, static function (Application $app): LedgerClient {
            $config = $app->make(Repository::class);
            return new LedgerClient(
                $app->make(SignedTransport::class),
                self::configString($config, 'installation_ref'),
                self::configString($config, 'environment'),
                self::configString($config, 'seller_ref'),
            );
        });
    }

    public function boot(Router $router, Repository $config): void
    {
        if ($config->get('billium.spi.enabled') === true) {
            $router->post('/billium/host-spi/v1', Endpoint::class);
        }
    }

    private static function configString(Repository $config, string $key): string
    {
        $value = $config->get('billium.'.$key);
        if (!is_string($value) || $value === '') {
            throw new InvalidArgumentException("Missing Billium configuration billium.{$key}.");
        }

        return $value;
    }
}
