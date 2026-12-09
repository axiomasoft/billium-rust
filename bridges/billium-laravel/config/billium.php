<?php

declare(strict_types=1);

return [
    'origin' => env('BILLIUM_ORIGIN'),
    'client_kid' => env('BILLIUM_CLIENT_KID'),
    'client_seed' => env('BILLIUM_CLIENT_SEED'),
    'server_kid' => env('BILLIUM_SERVER_KID'),
    'server_public_key' => env('BILLIUM_SERVER_PUBLIC_KEY'),
    'installation_ref' => env('BILLIUM_INSTALLATION_REF'),
    'environment' => env('BILLIUM_ENVIRONMENT'),
    'seller_ref' => env('BILLIUM_SELLER_REF'),
];
